//! Voxel data and greedy meshing.
//!
//! A single 16³ chunk. Meshing culls hidden faces (a face is only emitted when its
//! neighbour is empty) and then *greedily merges* adjacent coplanar faces into
//! large quads, so a flat surface becomes a handful of triangles instead of one
//! quad per block. Out-of-chunk neighbours count as empty unless the caller
//! says a border cell is covered ([`Chunk::build_mesh_occluded`]) -- a chunk on
//! its own cannot see its neighbour, so only the caller can. Merging also requires the same block id, not just the same
//! solidity, so a stone/soil boundary never gets one quad wearing one texture.
//!
//! The same pass makes the node's **water** mesh (issue #341, [`NodeMesh`]):
//! water is not solid, so the ground under it gets its faces as it would
//! under air, and a water cell gets a face of its own only toward a cell that
//! is neither water nor solid.

use crate::block::BlockId;
use crate::crowns::{leaf_light, UNDER_LEAVES};
use crate::face_light::{corner_light, seen, CellLight, CornerLight, MeshLight};
use crate::mesh::{Face, Mesh, NodeMesh, Vertex};
use crate::parent::{ParentLook, ParentView};
use crate::registry::BlockRegistry;
use crate::storage::{ChunkPayloadError, ChunkStorage};

/// What the mesher needs beyond a chunk's raw block ids: whether an id is
/// solid, and which texture-array layer a texture *name* occupies. Bundled
/// because the two always travel together and neither belongs to
/// `cubara-voxel` alone -- `layer_of` is supplied by `cubara-render`, which is
/// the only thing that knows what a texture-array layer is (`ARCHITECTURE.md`
/// Rule 4: this crate stays GPU-free, so it takes the mapping as a callback
/// rather than owning it). The mesher resolves a quad's `(BlockId, Face)` to a
/// texture *name* via `registry` (§3.2's `Sided` top/side/bottom, or `All`'s
/// one name), then `layer_of` turns that name into a GPU layer index -- face
/// selection is data the registry already owns, so it happens here rather
/// than in the shader (block 1.4b, `docs/PHASE1_ARCHITECTURE.md` §11).
#[derive(Clone, Copy)]
pub struct MeshContext<'a> {
    pub registry: &'a BlockRegistry,
    pub layer_of: &'a dyn Fn(&str) -> u32,
}

/// One cell of a greedy-mesh slice: the face orientation, its four corners'
/// ambient-occlusion levels, and which block it belongs to. Two cells only
/// merge into one quad when they are *equal* -- same orientation, same AO,
/// **and** same block -- so AO discontinuities and material boundaries both
/// correctly split the merge instead of blending into one wrong quad.
#[derive(Clone, Copy, PartialEq, Eq)]
struct MaskCell {
    /// 0 = no face here, +1 = faces toward +axis, -1 = toward -axis.
    sign: i8,
    /// Per-corner occlusion 0..=3 (3 = unoccluded/bright), in corner order c0..c3.
    ao: [u8; 4],
    /// Per corner, log2 of how many times wider the cell is than the shade
    /// at that corner ([`top_ao`]); all zero on a wall.
    ao_width: [u8; 4],
    /// The solid block this face belongs to (meaningless when `sign == 0`).
    block: BlockId,
    /// The light at its four corners (`docs/LIGHT.md` §6.1): faces merge
    /// only where they show the same light, as with their shade.
    light: CornerLight,
    /// Where the distance morph moves this face's corners ([`Morph`]): two
    /// faces that move differently never merge, which is what cuts a
    /// node's greedy quads at its parent's cell boundaries.
    morph: Morph,
    /// What the parent level draws where the morph takes this face (the
    /// colour morph, [`ParentFaces`](crate::ParentFaces)); `None` for a face that does not
    /// morph. Cells merge only where they show the same of their parent.
    parent: Option<ParentLook>,
}

const NO_CELL: MaskCell = MaskCell {
    sign: 0,
    ao: [0; 4],
    ao_width: [0; 4],
    block: BlockId::AIR,
    light: CornerLight::NONE,
    morph: Morph::Static,
    parent: None,
};

/// How far below the top of its cell the water surface is drawn, in
/// sixteenths of a block (issue #341, decision 2): the classic look, a thin
/// rim of bank above the water. Applied where the cell above a water cell is
/// not water -- to its top face, and to the upper edge of its side faces.
pub const WATER_SURFACE_DROP_16THS: u32 = 2;
const _: () = assert!(WATER_SURFACE_DROP_16THS <= crate::mesh::MAX_DROP_16THS);

/// What a cell **one step outside a node's lattice** is to the water inside
/// it -- the answer a node meshed on its own cannot give itself.
///
/// Water shows a face toward [`Open`](Self::Open) only. Across a node's
/// border that matters more than it does for solid blocks: a wall of water
/// left standing between two nodes of one sea is not hidden by anything, it
/// is a translucent sheet through the water every sixteen blocks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Beside {
    /// Neither water nor solid: air, or anything else water shows through.
    Open,
    /// More water: no face between the two, and no surface between them
    /// either where it is the cell above.
    Water,
    /// A solid block: it draws its own face toward the water.
    Solid,
}

/// One cell of a slice's **water** mask: which way the water's face looks,
/// how far its upper edge is lowered, and at which corners it is not. Two
/// cells merge only when they are equal, so faces with different drops never
/// share a quad; and two side by side with the same corners up have them along
/// the whole edge, which is one line still.
#[derive(Clone, Copy, PartialEq, Eq)]
struct WaterCell {
    /// 0 = no water face here, +1 = faces toward +axis, -1 = toward -axis.
    sign: i8,
    /// [`WATER_SURFACE_DROP_16THS`] where the cell above the water cell is
    /// not water, else 0. On a top face every corner is lowered by it, on a
    /// side face the two upper corners; a bottom face has none.
    drop: u8,
    /// The corners that stay at the top of the cell all the same
    /// ([`meet_higher_water`]), a bit each: 1 for a step along the slice's `u`
    /// and 2 for one along its `v`, counted together.
    up: u8,
    /// The light of the cell the face looks into. Of daylight one level a
    /// face, since water has no shade to lay it smooth with, and a wide sea
    /// stays one quad (`docs/LIGHT.md` §6.2). Of a lamp's a level a corner, as
    /// a block's face has it: a pond beside a torch would show each of its
    /// blocks as a square of its own.
    light: CornerLight,
}

const NO_WATER_FACE: WaterCell = WaterCell {
    sign: 0,
    drop: 0,
    up: 0,
    light: CornerLight::NONE,
};

/// What a node's mesh needs to morph toward the next coarser level of detail
/// (issue #380's study, 2026-11-20: CDLOD geomorphing on the height field):
/// per column of its lattice, and of the ring of columns just outside it,
/// four node-local **face rows** (block rows, one above the column's top
/// block):
///
/// - `top`: where the column's top face is drawn;
/// - `target`: where it is at full morph -- its parent cell's top face, or
///   `top` itself for a column that does not morph;
/// - `floor`: the lowest top face a neighbour drawn beside this column may
///   have. Inside the node that is `top`; in the ring outside it, the lowest
///   over the levels that neighbour may be drawn at, as the border faces are
///   decided (`cubara_world::mesh`'s `border_samples`);
/// - `target_floor`: the lowest the neighbour can stand at full morph:
///   `target` inside the node, and in the ring also the coarser level's top.
///
/// A riser of column `a` toward neighbour `b` spans rows `[min(top_a,
/// floor_b), top_a)` and at full morph `[min(target_a, target_floor_b),
/// target_a]`. Its rows move up or down the wall with its top, one for one
/// ([`Morph::target`]): a row that would pass below the new foot stops there,
/// and where the riser grows the room left at its foot is filled by a riser
/// laid down with no height (a latent one). So the morphed surface is the
/// staircase of the morphed tops, closed at every instant, and at full morph
/// it is the parent's -- with every row of it on one of the parent's rows,
/// which is what lets its colour be the parent's too (`parent`).
#[derive(Clone, Debug, PartialEq)]
pub struct MorphColumns {
    /// Lattice columns along x and z, the ring left out (16 for a node).
    pub n: i32,
    /// The level of the morph band that moves this node's vertices: the
    /// node's own level (`mesh.wgsl` reads that level's band).
    pub level: u32,
    /// `[top, target, floor, target_floor]` per column, at
    /// `(z + 1) * (n + 2) + (x + 1)` for `x`, `z` in `-1..=n`.
    pub columns: Vec<[i32; 4]>,
    /// Per column, as `columns`: whether it morphs -- plain ground that
    /// takes its parent's height, whether or not that height differs from
    /// its own. Only such a column's faces take their parent's colour.
    pub morphs: Vec<bool>,
    /// What the parent level draws over this node, for the colour morph;
    /// `None` leaves every face its own colour.
    pub parent: Option<ParentView>,
}

impl MorphColumns {
    /// Where the column at lattice `(x, z)`, `-1..=n` on each axis, is kept
    /// in `columns` and `morphs`.
    fn index(&self, x: i32, z: i32) -> usize {
        debug_assert!((-1..=self.n).contains(&x) && (-1..=self.n).contains(&z));
        ((z + 1) * (self.n + 2) + (x + 1)) as usize
    }

    /// The column at lattice `(x, z)`, `-1..=n` on each axis.
    pub fn at(&self, x: i32, z: i32) -> [i32; 4] {
        self.columns[self.index(x, z)]
    }

    /// Whether the column at lattice `(x, z)` morphs ([`MorphColumns::morphs`]).
    pub fn morphs_at(&self, x: i32, z: i32) -> bool {
        self.morphs[self.index(x, z)]
    }
}

/// Where the distance morph moves a face's corners, in node-local block
/// rows. Part of a [`MaskCell`]'s equality, so faces that move differently
/// are never merged into one quad.
///
/// **A face that moves is never merged across cells either** (`cell`,
/// `seg`): one quad per cell for a top, one per segment for a riser (its
/// rows still merge, up the one cell's wall). The factor is not linear
/// along an edge -- the metric is the larger of horizontal and twice the
/// vertical distance, and where an edge crosses the line where the two are
/// equal it bends to first order -- so a merged quad's edge leaves the
/// corner of a smaller quad that sits on it (a T-junction) by up to half a
/// pixel at the 288 m band, ten times the crack seal. The first flights
/// with the morph showed exactly that: single pixels of sky, persistent in
/// the settled frame, on the toward-peak flight and not without the morph.
/// With no merging across cells every horizontal edge that moves is shared
/// whole by the two faces on it; a T-junction along a vertical edge opens
/// nothing, since the morph moves vertices only up and down it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Morph {
    /// The morph leaves it where it is.
    Static,
    /// A column's top face, moving to row `target`; `cell` keeps it apart
    /// from its neighbours'.
    Top { target: i32, cell: i32 },
    /// A riser: rows `[s_bot, s_top)` move with its top, by `t_top - s_top`,
    /// onto `[t_bot, t_top]` -- one for one, so each lands on one row of the
    /// parent's riser and its texture is never stretched; a row that would
    /// pass below `t_bot` stops there. Where the riser grows, a latent riser
    /// fills its foot. `seg` keeps it apart from the next segment's.
    Riser {
        s_bot: i32,
        s_top: i32,
        t_bot: i32,
        t_top: i32,
        seg: i32,
    },
}

impl Morph {
    /// Where row `y` is at full morph: a whole row, always. A riser's map is
    /// extended past its own rows, so a skirt hung below it moves with its
    /// foot.
    ///
    /// **A riser's rows move with its top, one for one** (the colour morph):
    /// until then every point of a riser moved on the straight line from its
    /// rows to the parent's, so a riser one block tall that grew to three
    /// showed one tile stretched over three blocks, and one row of its own
    /// material over three of the parent's. Moved whole, each row lands on
    /// one of the parent's rows, tile on tile, and can carry that row's
    /// material and shade ([`ParentFaces`](crate::ParentFaces)). The shape is the same at every
    /// instant: only where the rows lie inside the riser's plane differs.
    fn target(self, y: i32) -> i32 {
        match self {
            Morph::Static => y,
            Morph::Top { target, .. } => target,
            Morph::Riser {
                s_top,
                t_bot,
                t_top,
                ..
            } => (y + t_top - s_top).max(t_bot),
        }
    }
}

/// The riser of column `own` toward the column `nb` beside it
/// ([`MorphColumns`]' two entries): its rows `[s_bot, s_top)` and where they
/// are at full morph. `None` where it never has any height -- neither as
/// built nor at full morph. Pure, and the only place the riser rule is
/// written.
///
/// **Its foot never rises beside a neighbour that does not move.** A column
/// keeps its height because it is not plain ground -- a pit, a cave mouth --
/// or stands beside such a column, and a pit is drawn *under* the column's
/// top: the foot of the riser beside it is where the pit's floor is, not
/// where the top would be. Lifted toward that top, it opened a gap over the
/// pit floor (single pixels of sky on the toward-peak flight, traced to a
/// level-2 pit at a node border). Beside a neighbour that moves -- plain
/// ground, drawn at its top -- the foot follows that neighbour's top.
pub fn riser_map(own: [i32; 4], nb: [i32; 4]) -> Option<[i32; 4]> {
    let [top, target, _, _] = own;
    let [nb_top, nb_target, floor, target_floor] = nb;
    let s_bot = top.min(floor);
    let mut t_bot = target.min(target_floor);
    if nb_target == nb_top {
        t_bot = t_bot.min(s_bot);
    }
    (top > s_bot || target > t_bot).then_some([s_bot, top, t_bot, target])
}

/// The part of `riser` ([`riser_map`]'s `[s_bot, s_top, t_bot, t_top]`)
/// that lies in a node's rows `0..rows`, and where it is at full morph.
///
/// **A riser vertex on the node's floor or ceiling moves only within the
/// riser's own target**: to the row itself, clamped into `t_bot..=t_top`,
/// not to where the riser's straight-line map would carry it. The node
/// across that floor or ceiling draws the rest of the riser, and it may be
/// a level coarser that does not move at all -- at the top and bottom of a
/// ring -- while this node is fully morphed: what it shows there is the
/// riser of the parent ground, and only the row itself (inside the target)
/// meets it. Carried along the line, the vertex left a gap between the two
/// nodes: frame 1796 of the toward-peak flight, a riser rows 159..161 ->
/// 160..163 whose row 160, the floor of a level-0 node on a level-1 one,
/// was lifted to 161.5 with nothing under it. Where the node across is the
/// same level both use this one rule, so they still meet; and given
/// `cubara_world::morph`'s rule that no column morphs across a floor of
/// its parent level, the clamp leaves the row where it is at every floor a
/// coarser node can meet.
fn riser_in_rows(riser: [i32; 4], rows: i32) -> [i32; 4] {
    let [s_bot, s_top, t_bot, t_top] = riser;
    let knot = |y: i32| y.clamp(t_bot, t_top);
    let (bot, to_bot) = if s_bot < 0 {
        (0, knot(0))
    } else {
        (s_bot, t_bot)
    };
    let (top, to_top) = if s_top > rows {
        (rows, knot(rows))
    } else {
        (s_top, t_top)
    };
    [bot, top, to_bot, to_top]
}

/// Standard voxel ambient occlusion for one face corner from its three neighbouring
/// voxels on the air side (the two edge voxels + the diagonal). Two solid edges fully
/// occlude the corner; otherwise each solid neighbour darkens it one step.
const fn vertex_ao(side1: bool, side2: bool, corner: bool) -> u8 {
    if side1 && side2 {
        0
    } else {
        3 - (side1 as u8 + side2 as u8 + corner as u8)
    }
}

/// A cubic chunk of `SIZE³` blocks, stored palette-compressed (see
/// [`ChunkStorage`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chunk {
    storage: ChunkStorage,
}

impl Chunk {
    pub const SIZE: usize = 16;
    /// Blocks in a chunk.
    pub const VOLUME: usize = Self::SIZE * Self::SIZE * Self::SIZE;

    #[inline]
    fn index(x: usize, y: usize, z: usize) -> usize {
        (z * Self::SIZE + y) * Self::SIZE + x
    }

    /// The block at a local position.
    #[inline]
    pub fn get(&self, x: usize, y: usize, z: usize) -> BlockId {
        self.storage.get(Self::index(x, y, z))
    }

    /// Set the block at a local position, promoting/re-packing storage as
    /// needed (see [`ChunkStorage`]).
    #[inline]
    pub fn set(&mut self, x: usize, y: usize, z: usize, id: BlockId) {
        self.storage.set(Self::index(x, y, z), id, Self::VOLUME);
    }

    /// Whether the block at a local position is solid, per `registry`. A
    /// block can be non-air and still not solid (e.g. a future transparent
    /// type), so this is a real registry lookup, not just "not air".
    #[inline]
    pub fn is_solid(&self, registry: &BlockRegistry, x: usize, y: usize, z: usize) -> bool {
        registry.is_solid(self.get(x, y, z))
    }

    /// Every block, `x` first, then `y`, then `z`: for who reads them all.
    pub fn blocks(&self) -> Vec<BlockId> {
        self.storage.ids(Self::VOLUME)
    }

    /// Build a chunk by asking `f` for each local block's id.
    ///
    /// Samples every cell into a flat buffer first, then chooses `Uniform` or
    /// `Palette` from the complete set in one pass
    /// ([`ChunkStorage::from_ids`]), rather than promoting/re-packing
    /// incrementally through [`set`](Self::set) 4096 times. Both are correct;
    /// this one measurably matters, because `f` is worldgen (real terrain
    /// sampling, not free) and a simple sampling loop is what lets the
    /// compiler optimise it the way it already did for the old all-`bool`
    /// representation -- routing every cell through the promote/repack state
    /// machine instead cost an **order of magnitude** on real terrain (~70ms
    /// -> ~1.0s over a radius-64 region), not just the palette bookkeeping's
    /// own small cost. See `BENCHMARKS.md`'s block-1.2 row.
    pub fn from_fn(mut f: impl FnMut(usize, usize, usize) -> BlockId) -> Self {
        let mut ids = Vec::with_capacity(Self::VOLUME);
        for z in 0..Self::SIZE {
            for y in 0..Self::SIZE {
                for x in 0..Self::SIZE {
                    ids.push(f(x, y, z));
                }
            }
        }
        Self {
            storage: ChunkStorage::from_ids(&ids),
        }
    }

    /// Whether the chunk has no solid blocks (nothing to mesh).
    pub fn is_empty(&self) -> bool {
        match &self.storage {
            ChunkStorage::Uniform(id) => *id == BlockId::AIR,
            // A palette chunk can still end up all-air (e.g. place then break
            // the one block that triggered promotion) -- the palette table
            // doesn't demote, so only a full scan is honest here.
            ChunkStorage::Palette { .. } => {
                (0..Self::VOLUME).all(|idx| self.storage.get(idx) == BlockId::AIR)
            }
        }
    }

    /// Encode this chunk's contents exactly as
    /// `docs/PHASE1_ARCHITECTURE.md` §7.3 specifies -- the in-memory
    /// [`ChunkStorage`] representation, and nothing else (save/load, block
    /// 1.9). Errors are [`ChunkPayloadError`]; see
    /// [`ChunkStorage::write_payload`].
    pub fn write_payload(&self) -> Result<Vec<u8>, ChunkPayloadError> {
        let mut out = Vec::new();
        self.storage.write_payload(&mut out)?;
        Ok(out)
    }

    /// Decode a payload [`write_payload`](Self::write_payload) produced.
    pub fn read_payload(bytes: &[u8]) -> Result<Self, ChunkPayloadError> {
        Ok(Self {
            storage: ChunkStorage::read_payload(bytes, Self::VOLUME)?,
        })
    }

    /// Rebuild this chunk with every id passed through `remap`, without
    /// touching the packed voxel index data at all -- only a palette's (or a
    /// uniform chunk's single) id values ever need translating, since an
    /// index only ever points *into* the palette, never names an id
    /// directly. Used by save/load (block 1.9) to translate a loaded
    /// chunk's saved ids into this process's current runtime ids (§7.2's
    /// `saved_id → runtime_id` remap). `None` from `remap` for any id
    /// present fails the whole chunk -- a corrupt or foreign save file, not
    /// something to patch over with air.
    pub fn remap_ids(&self, remap: impl Fn(BlockId) -> Option<BlockId>) -> Option<Chunk> {
        let storage = match &self.storage {
            ChunkStorage::Uniform(id) => ChunkStorage::Uniform(remap(*id)?),
            ChunkStorage::Palette {
                palette,
                bits,
                data,
            } => {
                let mut new_palette = Vec::with_capacity(palette.len());
                for &id in palette {
                    new_palette.push(remap(id)?);
                }
                ChunkStorage::Palette {
                    palette: new_palette,
                    bits: *bits,
                    data: data.clone(),
                }
            }
        };
        Some(Chunk { storage })
    }

    /// Greedy-mesh the chunk at full resolution (LOD 0). Vertices are node-local
    /// (0..SIZE); placing the chunk in the world is a GPU-side per-node origin,
    /// not something done here.
    ///
    /// **The opaque mesh only**, as are the other `build_mesh*` that return a
    /// [`Mesh`]: what a caller wants that draws solid blocks and nothing
    /// else. A chunk's water is the other half of
    /// [`build_node_mesh`](Self::build_node_mesh) and
    /// [`build_mesh_morph`](Self::build_mesh_morph).
    pub fn build_mesh(&self, ctx: &MeshContext) -> Mesh {
        self.build_mesh_occluded(ctx, |_, _, _| false)
    }

    /// Both meshes of the chunk on its own ([`NodeMesh`]): everything
    /// outside it taken as open air, so its solid blocks and its water alike
    /// get a face on every border.
    pub fn build_node_mesh(&self, ctx: &MeshContext) -> NodeMesh {
        self.build_mesh_morph(
            ctx,
            |_, _, _| false,
            |_, _, _| true,
            |_, _, _| false,
            |_, _, _| Beside::Open,
            None,
        )
    }

    /// [`build_mesh`](Self::build_mesh), leaving out faces nobody can see
    /// because the cell *just outside the chunk* covers them.
    ///
    /// `occluded(x, y, z)` is asked only about cells one step outside the
    /// chunk on exactly one axis (a coordinate of `-1` or `SIZE`), and answers
    /// whether a face of this chunk against that cell may be dropped. A chunk
    /// meshed on its own cannot know what is next to it, so without this every
    /// solid cell on its border gets a wall -- and where two solid chunks meet,
    /// both do. Those walls were 28% of the benchmark scene's triangles.
    ///
    /// The caller decides what "covered" means, because only the caller knows
    /// the neighbour -- and, across a change in level of detail, that is not a
    /// question of one cell (see `cubara_world::mesh`).
    pub fn build_mesh_occluded(
        &self,
        ctx: &MeshContext,
        occluded: impl Fn(i32, i32, i32) -> bool,
    ) -> Mesh {
        self.build_mesh_with_neighbours(ctx, occluded, |_, _, _| true)
    }

    /// [`build_mesh_occluded`](Self::build_mesh_occluded), also told where a
    /// neighbour **may be solid** -- `may_be_solid(x, y, z)` for a cell one step
    /// outside, like `occluded`.
    ///
    /// A skirt hangs one cell below a border wall to close the crack a
    /// neighbour at a different level of detail can leave. Where the cell
    /// beside it is air for every neighbour this chunk could have, there is no
    /// crack to close, and the skirt is just a strip hanging in the air -- over
    /// a cave, a grass-edged slab in the ceiling. So it is laid only where the
    /// neighbour may be solid.
    pub fn build_mesh_with_neighbours(
        &self,
        ctx: &MeshContext,
        occluded: impl Fn(i32, i32, i32) -> bool,
        may_be_solid: impl Fn(i32, i32, i32) -> bool,
    ) -> Mesh {
        self.build_mesh_morph(
            ctx,
            occluded,
            may_be_solid,
            |_, _, _| false,
            |_, _, _| Beside::Open,
            None,
        )
        .opaque
    }

    /// [`build_mesh_with_neighbours`](Self::build_mesh_with_neighbours),
    /// with the distance morph baked in where `morph` is given (issue #380's
    /// study, [`MorphColumns`]), and the ambient occlusion shaded across the
    /// chunk's border by `outside_solid(x, y, z)`: whether the neighbour holds
    /// a solid block at that cell, one step outside the chunk on one axis or
    /// several (issue #430).
    ///
    /// **The whole pass, both meshes** ([`NodeMesh`], issue #341): `beside(x,
    /// y, z)` says what the cell one step outside the chunk on one axis is to
    /// the water inside it ([`Beside`]).
    pub fn build_mesh_morph(
        &self,
        ctx: &MeshContext,
        occluded: impl Fn(i32, i32, i32) -> bool,
        may_be_solid: impl Fn(i32, i32, i32) -> bool,
        outside_solid: impl Fn(i32, i32, i32) -> bool,
        beside: impl Fn(i32, i32, i32) -> Beside,
        morph: Option<&MorphColumns>,
    ) -> NodeMesh {
        let light = MeshLight::FULL;
        self.build_mesh_lit(
            ctx,
            occluded,
            may_be_solid,
            outside_solid,
            beside,
            morph,
            light,
        )
    }

    /// [`build_mesh_morph`](Self::build_mesh_morph) in the light `light`
    /// gives its cells (`docs/LIGHT.md` §6.1): every face carries the light
    /// at its corners, and faces merge only where it is the same.
    #[allow(clippy::too_many_arguments)]
    pub fn build_mesh_lit(
        &self,
        ctx: &MeshContext,
        occluded: impl Fn(i32, i32, i32) -> bool,
        may_be_solid: impl Fn(i32, i32, i32) -> bool,
        outside_solid: impl Fn(i32, i32, i32) -> bool,
        beside: impl Fn(i32, i32, i32) -> Beside,
        morph: Option<&MorphColumns>,
        light: MeshLight,
    ) -> NodeMesh {
        let blocks = self.blocks();
        greedy_mesh_morph(
            [Self::SIZE as i32; 3],
            [1, 1, 1],
            |x, y, z| blocks[Self::index(x as usize, y as usize, z as usize)],
            occluded,
            may_be_solid,
            outside_solid,
            beside,
            ctx,
            morph,
            light,
        )
    }

    /// Greedy-mesh a downsampled copy for distant LOD. `level` halves the resolution
    /// each step (0 = full 16³, 1 = 8³, 2 = 4³, …), capped so the grid stays ≥ 1³. A
    /// coarse cell is solid when at least half the fine cells it covers are solid
    /// (majority, ties solid), taking on the first solid fine cell's id as its
    /// representative material. Vertices still span 0..SIZE, so a coarse chunk
    /// keeps the same world footprint as the full one — just with far fewer
    /// triangles.
    pub fn build_mesh_lod(&self, ctx: &MeshContext, level: u32) -> Mesh {
        let level = level.min(Self::SIZE.trailing_zeros()); // log2(SIZE)
        if level == 0 {
            return self.build_mesh(ctx);
        }
        let factor = 1i32 << level;
        let n = Self::SIZE as i32 / factor;
        let coarse = self.downsample(ctx.registry, level);
        greedy_mesh(
            [n; 3],
            [factor; 3],
            |x, y, z| {
                if x < 0 || y < 0 || z < 0 || x >= n || y >= n || z >= n {
                    BlockId::AIR
                } else {
                    coarse[((z * n + y) * n + x) as usize]
                }
            },
            |_, _, _| false,
            |_, _, _| true,
            ctx,
        )
    }

    /// Majority-downsampled block grid at `level` (side `SIZE >> level`): each
    /// coarse cell is solid when ≥ half of the `factor³` fine cells it covers
    /// are, taking the first solid fine cell's id as its representative
    /// material. Phase 1 has one non-air id in the whole world, so "first" is
    /// exact; true majority tie-breaking across materials is untested until
    /// real multi-material terrain lands, and isn't needed before then.
    fn downsample(&self, registry: &BlockRegistry, level: u32) -> Vec<BlockId> {
        let factor = 1usize << level;
        let n = Self::SIZE / factor;
        let threshold = (factor * factor * factor).div_ceil(2); // ≥ half ⇒ solid
        let mut coarse = vec![BlockId::AIR; n * n * n];
        for cz in 0..n {
            for cy in 0..n {
                for cx in 0..n {
                    let mut solid_count = 0usize;
                    let mut representative = BlockId::AIR;
                    for dz in 0..factor {
                        for dy in 0..factor {
                            for dx in 0..factor {
                                let id =
                                    self.get(cx * factor + dx, cy * factor + dy, cz * factor + dz);
                                if registry.is_solid(id) {
                                    solid_count += 1;
                                    if representative == BlockId::AIR {
                                        representative = id;
                                    }
                                }
                            }
                        }
                    }
                    coarse[(cz * n + cy) * n + cx] = if solid_count >= threshold {
                        representative
                    } else {
                        BlockId::AIR
                    };
                }
            }
        }
        coarse
    }
}

/// Greedy mesher over any lattice, with a size and a vertex-position scale per
/// axis (`dims`/`scale`, indexed 0=x, 1=y, 2=z). Sweeps slices along each axis,
/// builds a per-slice mask of visible faces (orientation + per-corner AO +
/// block), and merges equal cells into the largest quads. `block_at` answers
/// the block id in grid space (out of bounds = air); `scale[axis]` multiplies
/// that axis's vertex positions (1 for full res, `factor` for a uniformly
/// downsampled LOD today -- R1b gives each axis its own), keeping the world
/// footprint constant. Positions stay integers throughout -- the packed
/// [`Vertex`] format has no room for fractional coordinates, and greedy-meshed
/// corners never need one.
///
/// Every call today passes a cubic `dims` and a uniform `scale`; this is a
/// pure internal generalisation (`docs/PROPOSAL_LOD_TRANSITIONS.md` §3 R1's
/// "R1a"), proven output-identical to the single-`n`/single-`scale` version by
/// `tests::r1a_refactor_is_byte_identical_to_pre_refactor_main`.
///
/// `occluded` is [`Chunk::build_mesh_occluded`]'s: whether a border face of an
/// inside solid cell may be dropped because the outside cell covers it.
///
/// The opaque mesh only ([`Chunk::build_mesh`]).
pub(crate) fn greedy_mesh(
    dims: [i32; 3],
    scale: [i32; 3],
    block_at: impl Fn(i32, i32, i32) -> BlockId,
    occluded: impl Fn(i32, i32, i32) -> bool,
    may_be_solid: impl Fn(i32, i32, i32) -> bool,
    ctx: &MeshContext,
) -> Mesh {
    greedy_mesh_morph(
        dims,
        scale,
        block_at,
        occluded,
        may_be_solid,
        |_, _, _| false,
        |_, _, _| Beside::Open,
        ctx,
        None,
        MeshLight::FULL,
    )
    .opaque
}

/// The blocks of a mesher's lattice, read once: its three sweeps ask for each of them six
/// times, and the shades of its faces for more. Kept with one step round it, where every
/// block is air to the mesher ([`Beside`] and the light say what is really there).
struct Cells {
    dims: [i32; 3],
    /// How far on the next cell is along each axis.
    step: [usize; 3],
    /// Each cell's block, and whether that is solid.
    cells: Vec<(BlockId, bool)>,
    /// For each axis `d` a sweep goes along, the solid cells once more: a bit for each cell
    /// along the first of the slice's axes, row by row along the second, slice by slice.
    /// Most pairs of cells are the same on both sides, and so are passed by the row.
    solid: [Vec<u128>; 3],
    /// Whether anything else than air is not solid: water, or a torch.
    has_open_blocks: bool,
}

/// The two axes of the slices across `d`.
fn across(d: usize) -> (usize, usize) {
    ((d + 1) % 3, (d + 2) % 3)
}

impl Cells {
    fn read(
        dims: [i32; 3],
        registry: &BlockRegistry,
        block_at: impl Fn(i32, i32, i32) -> BlockId,
    ) -> Self {
        let round = dims.map(|n| n as usize + 2);
        let mut read = Self {
            dims,
            step: [1, round[0] * round[2], round[0]],
            cells: vec![(BlockId::AIR, false); round.iter().product()],
            solid: [0, 1, 2].map(|d| vec![0; (dims[d] * dims[across(d).1]) as usize]),
            has_open_blocks: false,
        };
        debug_assert!(dims.iter().all(|&n| n <= 128), "a row is one number");
        let ([nx, _, nz], mut last) = (dims, (BlockId::AIR, registry.is_solid(BlockId::AIR)));
        for y in 0..dims[1] {
            for z in 0..dims[2] {
                let row = read.place([0, y, z]);
                for (x, cell) in (0..dims[0]).zip(&mut read.cells[row..]) {
                    let block = block_at(x, y, z);
                    // Neighbours in a row are mostly the same block.
                    if block != last.0 {
                        last = (block, registry.is_solid(block));
                    }
                    *cell = last;
                    if last.1 {
                        read.solid[0][(x * nz + z) as usize] |= 1 << y;
                        read.solid[1][(y * nx + x) as usize] |= 1 << z;
                        read.solid[2][(z * dims[1] + y) as usize] |= 1 << x;
                    } else {
                        read.has_open_blocks |= block != BlockId::AIR;
                    }
                }
            }
        }
        read
    }

    /// Which of the pairs of cells across the slice boundary after `at` along `d` have one
    /// solid cell, in the slice's row `v`: a bit for each. Outside the lattice all is air.
    fn unlike(&self, d: usize, at: i32, v: i32) -> u128 {
        let rows = self.dims[across(d).1];
        let of = |slice: i32| match (0..self.dims[d]).contains(&slice) {
            true => self.solid[d][(slice * rows + v) as usize],
            false => 0,
        };
        of(at) ^ of(at + 1)
    }

    /// Which of the eight cells round the cell `(uu, vv)` of the slice `at` across `d` are
    /// solid, a bit for each, row by row and without the cell itself. `None` where one of
    /// them lies outside the lattice, whose blocks only the neighbours know.
    fn round(&self, d: usize, at: i32, (uu, vv): (i32, i32)) -> Option<u8> {
        let (u, v) = across(d);
        let within = (0..self.dims[d]).contains(&at)
            && (1..self.dims[u] - 1).contains(&uu)
            && (1..self.dims[v] - 1).contains(&vv);
        within.then(|| {
            let own = (at * self.dims[v] + vv) as usize;
            let row = |k: usize| (self.solid[d][k] >> (uu - 1)) as u8 & 7;
            let beside = row(own);
            row(own - 1) | (beside & 1) << 3 | (beside >> 2) << 4 | row(own + 1) << 5
        })
    }

    /// Where a cell is kept: one of the lattice, or a step outside it.
    fn place(&self, p: [i32; 3]) -> usize {
        (0..3).map(|k| (p[k] + 1) as usize * self.step[k]).sum()
    }

    /// The block of any cell: air outside the lattice.
    fn block(&self, p: [i32; 3]) -> BlockId {
        let inside = (0..3).all(|k| (0..self.dims[k]).contains(&p[k]));
        match inside {
            true => self.cells[self.place(p)].0,
            false => BlockId::AIR,
        }
    }
}

/// [`greedy_mesh`], baking the distance morph into every vertex when
/// `morph` is given (issue #380's study): each face is keyed by how the
/// morph moves it ([`Morph`]); a face that moves is not merged across cells
/// at all (a riser's rows still merge up its own cell's wall), faces that
/// stay merge as before, and each riser that only the morph opens (none as
/// built, some at full morph) is laid down with no height, a "latent"
/// riser. `None` is today's mesh, exactly.
///
/// The morph data is in the lattice's own columns, and its rows are the
/// lattice's rows: one block tall (`scale[1] == 1`), which every node mesh
/// is drawn on (level 0's chunks, and the coarse levels since issue #423).
///
/// **One pass, two meshes** ([`NodeMesh`], issue #341 decision 1). Every
/// pair of cells across a slice boundary is read once: where exactly one of
/// the two is solid it is a face of the opaque mesh, as it always was --
/// water is not solid, so nothing about that mesh changes where water stands
/// -- and where one is water and the other neither water nor solid it is a
/// face of the water mesh. Water against water and water against solid give
/// no water face. Across the lattice's border `beside` answers for the
/// outside cell ([`Beside`]); `block_at` is not asked, and need not know.
///
/// Water faces carry no shade, no skirt and no morph: the water mesh is the
/// lattice's water, where it is, with its surface lowered
/// ([`WATER_SURFACE_DROP_16THS`]).
#[allow(clippy::too_many_arguments)]
pub(crate) fn greedy_mesh_morph(
    dims: [i32; 3],
    scale: [i32; 3],
    block_at: impl Fn(i32, i32, i32) -> BlockId,
    occluded: impl Fn(i32, i32, i32) -> bool,
    may_be_solid: impl Fn(i32, i32, i32) -> bool,
    outside_solid: impl Fn(i32, i32, i32) -> bool,
    beside: impl Fn(i32, i32, i32) -> Beside,
    ctx: &MeshContext,
    morph: Option<&MorphColumns>,
    light: MeshLight,
) -> NodeMesh {
    debug_assert!(
        morph.is_none() || scale[1] == 1,
        "a morph is baked on block rows"
    );
    let morph_level = morph.map_or(0, |m| m.level);
    let mut mesh = Mesh::default();
    let mut water = Mesh::default();
    let mut runs = false;
    let cells = Cells::read(dims, ctx.registry, block_at);
    let block_at = |x: i32, y: i32, z: i32| cells.block([x, y, z]);

    // Whether the cell above a water cell of the lattice is water too --
    // where it is not, the water cell holds the surface, and is drawn
    // lowered. Above the lattice's top row the neighbour answers.
    let water_above = |x: i32, y: i32, z: i32| -> bool {
        if y + 1 >= dims[1] {
            beside(x, y + 1, z) == Beside::Water
        } else {
            ctx.registry.is_water(block_at(x, y + 1, z))
        }
    };

    // Whether water stands in a cell of the lattice or beside it. Water that
    // runs does not: its sheet comes down to the lower surface itself
    // (`stream.rs`). (Across a border the neighbour's word is all there is, and
    // that is one for both.)
    let stands = |x: i32, y: i32, z: i32| -> bool {
        if x < 0 || y < 0 || z < 0 || x >= dims[0] || y >= dims[1] || z >= dims[2] {
            return beside(x, y, z) == Beside::Water;
        }
        let id = block_at(x, y, z);
        let runs = || scale == [1; 3] && crate::stream::runs(ctx.registry.fluid_state(id));
        ctx.registry.is_water(id) && !runs()
    };

    // Whether a cell solidly shades its neighbours' faces: the lattice's own
    // blocks inside it, and across its edge -- on one axis or several, for a
    // corner diagonal to the node -- what `outside_solid` says the neighbour
    // holds (issue #430): a block's shade does not depend on where a node's
    // border runs. A caller with no neighbour says no, and is shaded as an
    // edge of open air. This is what every AO rule below reads.
    let solid = |x: i32, y: i32, z: i32| -> bool {
        if x < 0 || y < 0 || z < 0 || x >= dims[0] || y >= dims[1] || z >= dims[2] {
            outside_solid(x, y, z)
        } else {
            cells.cells[cells.place([x, y, z])].1
        }
    };

    // The light of a cell of the lattice or of one a step outside it, asked
    // for once: a corner reads the cells round it, and so do the corners of
    // the faces beside it. A cell's place holds 0 until it is asked.
    const ASKED: u16 = 1 << 15;
    const PASSES: u16 = 1 << 14;
    let lit_dims = [dims[0] + 2, dims[1] + 2, dims[2] + 2];
    let asked: Vec<std::cell::Cell<u16>> = match light {
        MeshLight::Uniform(_) => Vec::new(),
        MeshLight::Cells { .. } => {
            vec![std::cell::Cell::new(0); (lit_dims[0] * lit_dims[1] * lit_dims[2]) as usize]
        }
    };
    let lit = |p: [i32; 3]| -> Option<CellLight> {
        if let MeshLight::Uniform(all) = light {
            return Some(all);
        }
        // No face of the lattice has a corner further out than one step.
        if (0..3).any(|k| !(-1..=dims[k]).contains(&p[k])) {
            return None;
        }
        let at = ((p[1] + 1) * lit_dims[2] + p[2] + 1) * lit_dims[0] + p[0] + 1;
        let slot = &asked[at as usize];
        if slot.get() == 0 {
            let found = light.at(p);
            let code = found.map_or(0, |l| {
                PASSES | u16::from(l.sky) | u16::from(l.parent_sky) << 4 | u16::from(l.block) << 8
            });
            slot.set(ASKED | code);
            return found;
        }
        let code = slot.get();
        (code & PASSES != 0).then_some(CellLight {
            sky: (code & 15) as u8,
            parent_sky: (code >> 4 & 15) as u8,
            block: (code >> 8 & 15) as u8,
        })
    };

    for d in 0..3usize {
        let (u, v) = across(d);
        // `nd` bounds the sweep axis itself (and is the node-edge plane a
        // skirt checks against); `nu`/`nv` are this slice's own two axes, and
        // the mask below is sized and strided by them -- not by `nd`.
        let (nd, nu, nv) = (dims[d], dims[u], dims[v]);
        let mut pos = [0i32; 3];
        let mut step = [0i32; 3];
        step[d] = 1;

        // `mask[vv * nu + uu]`: the face at each slice cell.
        let mut mask = vec![NO_CELL; (nu * nv) as usize];
        // The same grid, kept after the merge loop consumes `mask`: does this
        // cell own a real face, or was one dropped as covered? A skirt must
        // never cover a cell that does -- see `push_skirt`.
        let mut has_own_face = vec![false; (nu * nv) as usize];
        // The slice's water faces, and whether it has any: most slices of
        // most nodes have none, and are not looked through for them.
        let mut water_mask = vec![NO_WATER_FACE; (nu * nv) as usize];
        let mut any_water;
        // Which cells of a slice have a face, row by row.
        let mut faces = vec![0u128; nv as usize];

        // Sweep the slice boundaries from -1 to nd-1; the face plane is at pos[d]+1.
        // Past nd there is nothing to read: a step outside the lattice every block is
        // air to the mesher ([`Cells`]), and two of those have no face between them.
        pos[d] = -1;
        while pos[d] < nd {
            // Build the mask for this slice boundary.
            any_water = false;
            has_own_face.fill(false);
            for vv in 0..nv {
                pos[v] = vv;
                pos[u] = 0;
                let row = cells.place(pos);
                let unlike = cells.unlike(d, pos[d], vv);
                faces[vv as usize] = unlike;
                // Only where something stands that is neither solid nor air can the rest have
                // a face too, the water's.
                let mut left = match cells.has_open_blocks {
                    true => u128::MAX >> (128 - nu),
                    false => unlike,
                };
                while left != 0 {
                    let uu = left.trailing_zeros() as i32;
                    left &= left - 1;
                    let idx = (vv * nu + uu) as usize;
                    pos[u] = uu;
                    let here = row + uu as usize * cells.step[u];
                    let (a_id, a) = cells.cells[here];
                    let (b_id, b) = cells.cells[here + cells.step[d]];
                    // The water face of this pair, if it has one: neither
                    // cell solid, and the two different (the common pairs --
                    // air on air, stone on stone -- stop here).
                    if !a && !b && a_id != b_id {
                        let (a_pos, b_pos) =
                            (pos, [pos[0] + step[0], pos[1] + step[1], pos[2] + step[2]]);
                        let cell = water_face(
                            ctx.registry.is_water(a_id),
                            ctx.registry.is_water(b_id),
                            // `a` is outside the lattice at the -1 boundary,
                            // `b` at `nd`: there the neighbour says what the
                            // water faces, not the air `block_at` reads.
                            (pos[d] == -1).then(|| beside(a_pos[0], a_pos[1], a_pos[2])),
                            (pos[d] + 1 == nd).then(|| beside(b_pos[0], b_pos[1], b_pos[2])),
                            d,
                            |own_is_a: bool| {
                                let w = if own_is_a { a_pos } else { b_pos };
                                water_above(w[0], w[1], w[2])
                            },
                        );
                        // Water that runs is laid corner by corner
                        // (`stream.rs`); a coarse node draws it as it does
                        // all water.
                        let own = if cell.sign > 0 { a_id } else { b_id };
                        let moves = cell.sign != 0
                            && scale == [1; 3]
                            && crate::stream::runs(ctx.registry.fluid_state(own));
                        runs |= moves;
                        let cell = if moves { NO_WATER_FACE } else { cell };
                        any_water |= cell.sign != 0;
                        // It looks into the cell that is not the water's.
                        let front = if cell.sign == 1 { b_pos } else { a_pos };
                        water_mask[idx] = match cell.sign {
                            0 => cell,
                            _ => WaterCell {
                                light: water_light(lit, front, (u, v)),
                                ..cell
                            },
                        };
                    }
                    let mut sign = if a == b {
                        0
                    } else if a {
                        1
                    } else {
                        -1
                    };
                    // A border face covered by its neighbour: dropped, and
                    // remembered as covered so no skirt is laid over it
                    // either. `a` is outside at the -1 boundary, `b` at nd.
                    let covered = (sign == 1
                        && pos[d] + 1 == nd
                        && occluded(pos[0] + step[0], pos[1] + step[1], pos[2] + step[2]))
                        || (sign == -1 && pos[d] == -1 && occluded(pos[0], pos[1], pos[2]));
                    if covered {
                        sign = 0;
                        faces[vv as usize] &= !(1 << uu);
                    }
                    mask[idx] = if sign == 0 {
                        NO_CELL
                    } else {
                        // Occluders sit on the empty side of the face plane. pos[d]
                        // is still the pre-advance boundary here.
                        let air_d = if sign == 1 { pos[d] + 1 } else { pos[d] };
                        let block = if sign == 1 { a_id } else { b_id };
                        let ao = match cells.round(d, air_d, (uu, vv)) {
                            Some(round) => SHADES[round as usize],
                            None => face_ao_of(&solid, d, u, v, air_d, uu, vv),
                        };
                        // A leaf of a wood has one shade a face, and one daylight.
                        let whole = ctx.registry.is_lit_by_the_face(block);
                        let front = |du: i32, dv: i32| {
                            let mut p = [0i32; 3];
                            p[d] = air_d;
                            p[u] = uu + du;
                            p[v] = vv + dv;
                            p
                        };
                        let (ao, ao_width) = if whole {
                            let mean = (ao.iter().sum::<u8>() + 2) / 4;
                            let shaded_wall = d != 1
                                && lit(front(0, 0))
                                    .is_some_and(|own| is_a_leafs_shade(leaf_light(own.sky)));
                            let top = d == 1 && sign == 1;
                            ([leaf_ao(mean, top, scale[0] > 1, shaded_wall); 4], [0; 4])
                        } else if d == 1 {
                            top_ao(&solid, scale, air_d, sign, uu, vv, ao)
                        } else {
                            let ao = wall_ao(&solid, scale, (d, u, v), air_d, sign, (uu, vv), ao);
                            (ao, [0; 4])
                        };
                        let rock = || match light {
                            MeshLight::Uniform(all) => all,
                            MeshLight::Cells { covered, .. } => {
                                let p = front(0, 0);
                                covered(p[0], p[1], p[2])
                            }
                        };
                        let light = if whole {
                            let own = lit(front(0, 0)).unwrap_or_else(rock);
                            let mut light = CornerLight::flat(CellLight {
                                sky: leaf_light(own.sky),
                                parent_sky: leaf_light(own.parent_sky),
                                ..own
                            });
                            // A lamp's falls over leaves as over anything.
                            if own.block > 0 {
                                let round = |du, dv| lit(front(du, dv));
                                light.block = corner_light(round, || own).block;
                            }
                            light
                        } else {
                            corner_light(|du, dv| lit(front(du, dv)), rock)
                        };
                        MaskCell {
                            sign,
                            ao,
                            ao_width,
                            block,
                            light,
                            morph: Morph::Static,
                            parent: None,
                        }
                    };
                    has_own_face[idx] = sign != 0 || covered;
                }
            }

            pos[d] += 1; // advance to the face plane

            // The distance morph: key every face by how it moves, before the
            // merge, and note the risers only the morph opens.
            let latent = match morph {
                Some(columns) => key_morph(
                    &mut mask,
                    columns,
                    (d, nu, nv),
                    pos[d],
                    scale,
                    &|x, y, z| block_at(x, y, z),
                    ctx.registry,
                ),
                None => Vec::new(),
            };

            // Greedily merge the mask into quads.
            merge_mask(&mut mask, &mut faces, nu, NO_CELL, |i, j, w, h, m| {
                push_quad(
                    &mut mesh,
                    d,
                    u,
                    v,
                    pos[d],
                    i,
                    j,
                    w,
                    h,
                    m.sign,
                    (m.ao, m.ao_width, m.light),
                    m.block,
                    ctx,
                    scale,
                    (m.morph, morph_level),
                    m.parent.zip(morph.and_then(|c| c.parent.as_ref())),
                );
                push_skirt(
                    &mut mesh,
                    d,
                    u,
                    v,
                    pos[d],
                    i,
                    j,
                    w,
                    h,
                    nd,
                    nu,
                    m,
                    ctx,
                    scale,
                    &has_own_face,
                    &may_be_solid,
                    morph_level,
                );
            });
            // And the water's, the same way; the merge leaves the mask
            // empty for the next slice.
            if any_water {
                meet_higher_water(&mut water_mask, (d, u, v), (nu, nv), pos[d], stands);
                let rows = water_mask.chunks_exact(nu as usize);
                let mut faces: Vec<u128> = rows
                    .map(|row| {
                        let faces = row.iter().zip(0..).filter(|(cell, _)| cell.sign != 0);
                        faces.fold(0, |all, (_, u)| all | 1 << u)
                    })
                    .collect();
                merge_mask(
                    &mut water_mask,
                    &mut faces,
                    nu,
                    NO_WATER_FACE,
                    |i, j, w, h, m| {
                        push_water_quad(&mut water, (d, u, v), pos[d], (i, j, w, h), m, scale);
                    },
                );
            }
            for l in latent {
                // It has no height until the morph opens it, and then looks
                // into the cell beside the ground it rises from.
                let mut front = [0i32; 3];
                front[d] = if l.sign == 1 { pos[d] } else { pos[d] - 1 };
                front[1] = l.y;
                front[2 - d] = l.seg;
                push_latent_riser(
                    &mut mesh,
                    (d, u, v),
                    pos[d],
                    (l, lit(front).unwrap_or(CellLight::DARK)),
                    ctx,
                    scale,
                    morph_level,
                    morph.and_then(|c| c.parent.as_ref()),
                );
            }
        }
    }
    mesh.group_by_face();
    water.group_by_face();
    NodeMesh {
        opaque: mesh,
        water,
        runs,
    }
}

/// Greedily merge a slice's `mask` (`mask[j * nu + i]`) into the largest
/// rectangles of **equal** cells, widest first along `u` and then as tall as
/// that width allows along `v`, and hand each to `emit(i, j, w, h, cell)`.
/// `faces` says which cells hold a face, a bit for each row by row; merged
/// cells are set to `none`, so both come back empty. The one merge, for the
/// opaque mask and the water mask alike.
fn merge_mask<C: Copy + PartialEq>(
    mask: &mut [C],
    faces: &mut [u128],
    nu: i32,
    none: C,
    mut emit: impl FnMut(i32, i32, i32, i32, C),
) {
    let nv = faces.len() as i32;
    for j in 0..nv {
        while faces[j as usize] != 0 {
            let i = faces[j as usize].trailing_zeros() as i32;
            let m = mask[(j * nu + i) as usize];

            // Grow the quad width along u, then height along v — only over
            // cells with an identical face (same orientation, AO *and* block).
            let mut w = 1i32;
            while i + w < nu && mask[(j * nu + i + w) as usize] == m {
                w += 1;
            }
            let mut h = 1i32;
            'height: while j + h < nv {
                for k in 0..w {
                    if mask[((j + h) * nu + i + k) as usize] != m {
                        break 'height;
                    }
                }
                h += 1;
            }

            emit(i, j, w, h, m);

            // Consume the merged cells.
            let merged = (u128::MAX >> (128 - w)) << i;
            for l in 0..h {
                faces[(j + l) as usize] &= !merged;
                let from = ((j + l) * nu + i) as usize;
                mask[from..from + w as usize].fill(none);
            }
        }
    }
}

/// The water face between two cells `a` and `b` that are both not solid, `b`
/// one step along axis `d` from `a` (issue #341, decision 1): a face of the
/// one that is water, toward the other, when the other is neither water nor
/// solid. `a_outside`/`b_outside` is the neighbour's word for a cell outside
/// the lattice ([`Beside`]), which overrides what was read there.
///
/// `water_above(own_is_a)` says whether the cell above the water cell is
/// water as well; where it is not the face is lowered
/// ([`WATER_SURFACE_DROP_16THS`]) -- except a bottom face, whose corners are
/// all at the foot of the cell.
fn water_face(
    a_is_water: bool,
    b_is_water: bool,
    a_outside: Option<Beside>,
    b_outside: Option<Beside>,
    d: usize,
    water_above: impl Fn(bool) -> bool,
) -> WaterCell {
    let kind = |is_water: bool, outside: Option<Beside>| match outside {
        Some(beside) => beside,
        None if is_water => Beside::Water,
        None => Beside::Open,
    };
    // The face is the water cell's, and only a cell of this lattice has
    // faces here: water outside it, beside air inside, is the neighbour's to
    // draw -- drawn here as well it would be blended twice.
    let sign = match (kind(a_is_water, a_outside), kind(b_is_water, b_outside)) {
        (Beside::Water, Beside::Open) if a_outside.is_none() => 1i8,
        (Beside::Open, Beside::Water) if b_outside.is_none() => -1,
        _ => return NO_WATER_FACE,
    };
    // A top face is at the top of its cell, a bottom face at the foot.
    let lowered = match (d, sign) {
        (1, 1) => true,
        (1, _) => false,
        _ => !water_above(sign == 1),
    };
    WaterCell {
        sign,
        drop: if lowered {
            WATER_SURFACE_DROP_16THS as u8
        } else {
            0
        },
        up: 0,
        // The caller's to say: it knows the cells.
        light: CornerLight::NONE,
    }
}

/// The light of a water face that looks into the cell `front`, `u` and `v`
/// being the axes it lies along ([`WaterCell::light`]): one daylight for the
/// face, and the lamps' at each corner as an opaque face has it
/// ([`corner_light`]), so the faces round a corner agree. `lit` is the light of
/// a cell, `None` where none passes.
fn water_light(
    lit: impl Fn([i32; 3]) -> Option<CellLight>,
    front: [i32; 3],
    (u, v): (usize, usize),
) -> CornerLight {
    let own = lit(front).unwrap_or(CellLight::DARK);
    let round = |du: i32, dv: i32| {
        let mut p = front;
        p[u] += du;
        p[v] += dv;
        lit(p)
    };
    CornerLight {
        block: corner_light(round, || own).block,
        ..CornerLight::flat(own)
    }
}

/// **Where two waters stand a block apart, the lower one comes up to the foot
/// of the higher.** Lowered there as everywhere else, it leaves the top of the
/// higher one's bed bare between the two, two sixteenths of a block all along
/// the step: from near by a line of sand across the river, and from far off a
/// row of single dots. So of every lowered face in `mask` the corners stay at
/// the top of the cell where water `stands` in the row above, in one of the
/// four columns round the corner: a corner belongs to all of them, and every
/// face that ends there says the same of it.
fn meet_higher_water(
    mask: &mut [WaterCell],
    (d, u, v): (usize, usize, usize),
    (nu, nv): (i32, i32),
    plane: i32,
    stands: impl Fn(i32, i32, i32) -> bool,
) {
    // Only a lowered face has a corner to leave up. And the tops of a slice lie in one
    // row: over nearly all water there is no more.
    let higher = || (-1..=nv).any(|x| (-1..=nu).any(|z| stands(x, plane, z)));
    if mask.iter().all(|cell| cell.drop == 0) || (d == 1 && !higher()) {
        return;
    }
    for j in 0..nv {
        for i in 0..nu {
            let cell = &mut mask[(j * nu + i) as usize];
            if cell.drop == 0 {
                continue;
            }
            for (bit, (a, b)) in [(0, 0), (1, 0), (0, 1), (1, 1)].into_iter().enumerate() {
                // A side's row is its cell's: only its upper corners lie at the surface.
                let upper = match d {
                    0 => a == 1,
                    1 => true,
                    _ => b == 1,
                };
                let mut at = [0; 3];
                (at[d], at[u], at[v]) = (plane, i + a, j + b);
                let [x, y, z] = at;
                let round = [(x - 1, z - 1), (x, z - 1), (x - 1, z), (x, z)];
                if upper && round.into_iter().any(|(x, z)| stands(x, y, z)) {
                    cell.up |= 1 << bit;
                }
            }
        }
    }
}

/// Emit one merged quad of the water mesh: [`push_quad`]'s corners, as water
/// vertices ([`Vertex::with_drop`]). A top face is lowered whole, a side
/// face along its upper edge, but for the corners that stay up.
fn push_water_quad(
    mesh: &mut Mesh,
    (d, u, v): (usize, usize, usize),
    plane: i32,
    (i, j, w, h): (i32, i32, i32, i32),
    cell: WaterCell,
    scale: [i32; 3],
) {
    let face = Face::from_axis_sign(d, cell.sign);
    let (verts, _) = quad_corners(d, u, v, plane, (i, j, w, h), cell.sign);
    // The light follows the corners' reorder for a -d face.
    let light = if cell.sign == 1 {
        cell.light
    } else {
        cell.light.turned()
    };
    let top = verts.iter().map(|c| c[1]).max().unwrap_or(0);
    let start = mesh.vertices.len() as u32;
    for (k, c) in verts.iter().enumerate() {
        let lit = light.at(k);
        let bit = u8::from(c[u] > i) + 2 * u8::from(c[v] > j);
        let up = cell.up >> bit & 1 == 1;
        let drop = if (d == 1 || c[1] == top) && !up {
            cell.drop as u32
        } else {
            0
        };
        mesh.vertices.push(
            Vertex::new(
                (c[0] * scale[0]) as u32,
                (c[1] * scale[1]) as u32,
                (c[2] * scale[2]) as u32,
                // No shade: water is not shaded by its neighbours, and
                // `water.wgsl` does not read this.
                3,
                face,
                // Water has one texture, which its pipeline knows.
                0,
            )
            .with_drop(drop)
            .with_sky(lit.sky.into(), lit.parent_sky.into())
            .with_block_light(lit.block.into(), false),
        );
    }
    // Cut as a block's face is ([`push_quad`]): along the diagonal its light
    // asks for, and the same one as ever where the light is one.
    let bright = |k: usize| seen(3, light.at(k));
    let cut = if bright(0) + bright(2) > bright(1) + bright(3) {
        [1, 2, 3, 1, 3, 0]
    } else {
        [0, 1, 2, 0, 2, 3]
    };
    mesh.indices.extend(cut.map(|corner| start + corner));
}

/// A riser the morph opens where the mesh as built has none: column `a`
/// stands no higher than its neighbour, but its parent stands higher than
/// the neighbour's ([`riser_map`]) -- or the foot of a riser that grows,
/// where its rows, moving with its top, leave room ([`Morph::target`]).
/// Laid down with no height at row `y`, on the face plane, one cell long;
/// the morph lifts its top edge to `t_top` and its foot to `t_bot`.
#[derive(Clone, Copy, Debug)]
struct LatentRiser {
    /// The cell along the plane's horizontal axis (`v` for an x slice, `u`
    /// for a z slice).
    seg: i32,
    sign: i8,
    y: i32,
    t_bot: i32,
    t_top: i32,
    block: BlockId,
    /// Whether its column morphs, so takes its parent's colour.
    morphs: bool,
}

/// The point in the middle of a face's cell at full morph, in node-local
/// blocks: lattice cell `(i, j)` of a slice along `d` on lattice plane
/// `plane`, with the cell's rows at full morph `[y0, y1]` on a wall (a top's
/// row is its plane). What [`ParentView::look_up`] is asked.
fn cell_centre(
    d: usize,
    plane: i32,
    horizontal: i32,
    (y0, y1): (i32, i32),
    scale: [i32; 3],
) -> [f32; 3] {
    let mid = (y0 + y1) as f32 / 2.0;
    let h = (horizontal as f32 + 0.5) * scale[if d == 0 { 2 } else { 0 }] as f32;
    match d {
        0 => [(plane * scale[0]) as f32, mid, h],
        2 => [h, mid, (plane * scale[2]) as f32],
        _ => unreachable!("a wall is along x or z"),
    }
}

/// Key every face of one slice's `mask` by how the distance morph moves it
/// ([`Morph`]) and by what its parent draws where it goes
/// ([`MaskCell::parent`]), and return the risers only the morph opens.
/// `(d, nu, nv)` is the slice's sweep axis and its two extents, `plane` the
/// face plane's lattice coordinate along `d`; `block_at(x, y, z)` is the
/// lattice's own block (out of range is air).
///
/// - A top face (`d == 1`, facing up) on the plane of its column's `top`
///   moves to the column's `target`.
/// - A side face of column `a` toward its neighbour `b`, in the rows
///   `[s_bot, s_top)` of `a`'s riser toward `b` ([`riser_map`]), moves on
///   that riser's map; anything else (a cave's walls, an overhang) stays.
/// - A riser with no rows as built but some at full morph is returned, and
///   so is the foot of a riser that grows ([`Morph::target`]).
///
/// A face that would move nowhere is keyed [`Morph::Static`], so a column
/// that does not morph merges as it does without a morph. A face of a
/// column that morphs is given its parent's look wherever the parent draws
/// a face of the same direction under its cell's middle at full morph,
/// moving or not; a riser row that closes up at full morph gets none.
#[allow(clippy::too_many_arguments)]
fn key_morph(
    mask: &mut [MaskCell],
    columns: &MorphColumns,
    (d, nu, nv): (usize, i32, i32),
    plane: i32,
    scale: [i32; 3],
    block_at: &dyn Fn(i32, i32, i32) -> BlockId,
    registry: &BlockRegistry,
) -> Vec<LatentRiser> {
    let mut latent = Vec::new();
    let parent = columns.parent.as_ref();
    if d == 1 {
        // u = z, v = x: `mask[x * nz + z]`.
        for x in 0..nv {
            for z in 0..nu {
                let cell = &mut mask[(x * nu + z) as usize];
                if cell.sign != 1 {
                    continue;
                }
                let [top, target, _, _] = columns.at(x, z);
                if top != plane {
                    continue;
                }
                if target != top {
                    cell.morph = Morph::Top {
                        target,
                        cell: x * columns.n + z,
                    };
                }
                if let (Some(p), true) = (parent, columns.morphs_at(x, z)) {
                    let centre = [
                        (x as f32 + 0.5) * scale[0] as f32,
                        target as f32,
                        (z as f32 + 0.5) * scale[2] as f32,
                    ];
                    cell.parent = p.look_up(Face::PosY, centre);
                }
            }
        }
        return latent;
    }
    // An x slice: u = y, v = z, `mask[z * ny + y]`, segments along z. A z
    // slice: u = x, v = y, `mask[y * nx + x]`, segments along x.
    let (ny, segments) = if d == 0 { (nu, nv) } else { (nv, nu) };
    for seg in 0..segments {
        for sign in [1i8, -1] {
            // The solid column and the one beside it, across the plane.
            let (own, other) = if sign == 1 {
                (plane - 1, plane)
            } else {
                (plane, plane - 1)
            };
            let column = |k: i32| {
                if d == 0 {
                    columns.at(k, seg)
                } else {
                    columns.at(seg, k)
                }
            };
            let n = columns.n;
            if !(0..n).contains(&own) {
                continue;
            }
            let morphs = if d == 0 {
                columns.morphs_at(own, seg)
            } else {
                columns.morphs_at(seg, own)
            };
            let Some(riser) = riser_map(column(own), column(other)) else {
                continue;
            };
            let [s_bot, s_top, t_bot, t_top] = riser_in_rows(riser, ny);
            let moves = s_bot != t_bot || s_top != t_top;
            let key = Morph::Riser {
                s_bot,
                s_top,
                t_bot,
                t_top,
                seg,
            };
            let face = Face::from_axis_sign(d, sign);
            for y in s_bot.max(0)..s_top.min(ny) {
                let idx = if d == 0 { seg * nu + y } else { y * nu + seg };
                let cell = &mut mask[idx as usize];
                if cell.sign != sign {
                    continue;
                }
                if moves {
                    cell.morph = key;
                }
                let rows = (key.target(y), key.target(y + 1));
                if let (Some(p), true, true) = (parent, morphs, rows.1 > rows.0) {
                    cell.parent = p.look_up(face, cell_centre(d, plane, seg, rows, scale));
                }
            }
            let at = |y: i32| {
                if d == 0 {
                    (own, y, seg)
                } else {
                    (seg, y, own)
                }
            };
            // The foot a growing riser leaves as its rows move up with its
            // top ([`Morph::target`]).
            let foot = s_bot + t_top - s_top;
            if moves && s_bot < s_top && foot > t_bot && (0..ny).contains(&s_bot) {
                let (x, y, z) = at(s_bot);
                let block = block_at(x, y, z);
                if registry.is_solid(block) {
                    latent.push(LatentRiser {
                        seg,
                        sign,
                        y: s_bot,
                        t_bot,
                        t_top: foot,
                        block,
                        morphs,
                    });
                }
            }
            let [s_bot, s_top, t_bot, t_top] = riser;
            if s_bot == s_top && (0..ny).contains(&(s_top - 1)) {
                let (x, y, z) = at(s_top - 1);
                let block = block_at(x, y, z);
                if registry.is_solid(block) {
                    latent.push(LatentRiser {
                        seg,
                        sign,
                        y: s_top,
                        t_bot,
                        t_top,
                        block,
                        morphs,
                    });
                }
            }
        }
    }
    latent
}

/// The four corners' AO for the face cell at (`uu`,`vv`) whose empty side is the
/// `air_d` layer along axis `d`, asked of anything that can say whether a cell
/// is solid. Corner order matches `push_quad`'s c0..c3: (0,0), (1,0), (1,1),
/// (0,1) in the (`u`,`v`) axes.
///
/// The one corner rule: the mesher bakes it, and a caller with no blocks to
/// look up -- `cubara_world`'s `WorldGen::ground_faces` works out how open
/// level 0's faces are from the height field alone -- must use it rather than
/// a copy (`ARCHITECTURE.md` Rule 5).
///
/// On a coarse lattice this is where a corner's AO starts, not what is
/// baked: [`top_ao`] and [`wall_ao`] take it from here (issue #423). What a
/// node shows is measured from its mesh
/// (`crates/render/tests/lod_consistency`).
pub fn face_ao_of(
    solid: &impl Fn(i32, i32, i32) -> bool,
    d: usize,
    u: usize,
    v: usize,
    air_d: i32,
    uu: i32,
    vv: i32,
) -> [u8; 4] {
    let occluded = |du: i32, dv: i32| -> bool {
        let mut p = [0i32; 3];
        p[d] = air_d;
        p[u] = uu + du;
        p[v] = vv + dv;
        solid(p[0], p[1], p[2])
    };
    // The four cells beside it, each of them beside two corners, and the one between two of
    // them only where it can still shade the corner more: eight cells at most.
    let beside_u = [occluded(-1, 0), occluded(1, 0)];
    let beside_v = [occluded(0, -1), occluded(0, 1)];
    [(0, 0), (1, 0), (1, 1), (0, 1)].map(|(cu, cv)| {
        let (side_u, side_v) = (beside_u[cu], beside_v[cv]);
        let between = || occluded(2 * cu as i32 - 1, 2 * cv as i32 - 1);
        vertex_ao(side_u, side_v, !(side_u && side_v) && between())
    })
}

/// [`face_ao_of`] by which of the cells round the face's own are solid ([`Cells::round`]):
/// most faces have them all inside the lattice, and read three rows for it.
const SHADES: [[u8; 4]; 256] = {
    const fn corner(round: usize, [side_u, side_v, between]: [u8; 3]) -> u8 {
        vertex_ao(
            round >> side_u & 1 == 1,
            round >> side_v & 1 == 1,
            round >> between & 1 == 1,
        )
    }
    let mut shades = [[0; 4]; 256];
    let mut round = 0;
    while round < 256 {
        shades[round] = [
            corner(round, [3, 1, 0]),
            corner(round, [4, 1, 2]),
            corner(round, [4, 6, 7]),
            corner(round, [3, 6, 5]),
        ];
        round += 1;
    }
    shades
};

/// Whether `sky` is the one daylight leaves have in the shade of a wood ([`leaf_light`]).
fn is_a_leafs_shade(sky: u8) -> bool {
    sky == leaf_light(UNDER_LEAVES)
}

/// How open a whole face of a wood's leaf is, whose corners are `mean` in the mean: a top
/// by whether a higher leaf stands beside it, a side or an underside by whether it is deep
/// in a corner, and on a `wide` cell the top alone. More shades would cut a crown in more
/// faces, and nobody would see them on leaves.
///
/// **A wall in the shade takes no corner shade** (`shaded_wall`): it has a level less of
/// daylight already, and with both a row of a crown that lies a block or two deeper than
/// those over and under it was a black slit, a third as bright as the leaves round it.
fn leaf_ao(mean: u8, top: bool, wide: bool, shaded_wall: bool) -> u8 {
    if shaded_wall {
        return 3;
    }
    match (top, mean) {
        (true, 0..=2) => 2,
        (false, 0 | 1) if !wide => 1,
        _ => 3,
    }
}

/// For a top or bottom face cell at (`uu`, `vv`) = (z, x) whose empty side is
/// the layer `air_d`: per corner (in [`face_ao_of`]'s order), its AO on a
/// coarse lattice (`own` is what [`face_ao_of`] says of the cell), and log2 of
/// how many times wider the cell is than the shade the corner's occluders
/// cast on it. `mesh.wgsl` lightens the corner's AO by that factor.
///
/// **A level-0 block's shade is one block wide, and a slope has one per
/// block.** A coarse cell `W` blocks wide stands for `W` columns. Beside a
/// riser one block tall, level 0 has one shaded column of them, so the
/// cell's shade is a `W`-th as strong: that was R1c's whole rule (issue #327
/// decision 5), and it is right for a single step. But a coarse riser `k`
/// blocks tall on a slope stands for a staircase of `k` level-0 steps, each
/// shading the column at its foot: `min(k, W)` of the `W` columns are shaded,
/// not one. Scaling every riser's shade down by `W` made every coarse slope
/// lighter than its blocks -- 7 to 14/255 on the tops of a mountain face,
/// the largest colour difference between the levels (issue #423, measured by
/// `crates/render/tests/lod_consistency`). So the factor is `W / min(k, W)`,
/// to a power of two (the vertex has two bits for it), with `k` the height
/// of the corner's occluding columns, counted up from the air layer.
///
/// **Which column, which power of two, and which occluders** -- all three
/// chosen from the same measurement, not derived (per footprint, forty
/// footprints):
/// - `k` is the taller of the two *side* neighbours when either occludes,
///   and the diagonal neighbour's only when it occludes alone. At level 0
///   the shade across a top's edge is cast by the column beside that edge;
///   the diagonal one adds a corner to it and does not widen it. Taking the
///   tallest of all three shaded diagonal slopes at full strength, where
///   only some of level 0's columns have that corner: 1.9 to 2.4/255 too
///   dark at level 1, against 1.1 to 1.4 this way.
/// - a band between two powers of two goes to the nearer one, and **a tie
///   goes down** (a riser of 3 beside a 4-block cell shades 2, not 4).
///   Up left level 2's tops 2.6 to 3.4/255 too dark on every kind of slope;
///   down, 1.3 to 2.2.
/// - **every occluder darkens a corner's band, however short** (issue #430;
///   issue #423 had it count only if at least half as tall as the riser that
///   sets the band). #423 chose that against a level 0 that left the next
///   chunk out of its ambient occlusion -- lighter than its own blocks at
///   every chunk edge -- so a coarse top had to be lighter than the blocks
///   too. #430 gave level 0 its neighbours, and a coarse top then came out
///   lighter than level 0 by 0.01 to 0.03 of its light on gentle ground.
///   Counting every occluder: worst
///   tops per level 0.99, 2.01, 2.60 (per footprint, /255; 1.96, 2.75, 3.45
///   with the half rule and level 0 as it now is; 1.48, 1.93, 2.98 before
///   #430 against the old level 0).
///
/// An open corner keeps log2 of `W`, as before: its AO is full whatever the
/// factor, and one value across open corners keeps the greedy merge whole.
/// At `W = 1` (level 0) `own` -- [`face_ao_of`]'s corners -- comes back as it
/// is, with every width zero.
#[allow(clippy::too_many_arguments)]
fn top_ao(
    solid: &impl Fn(i32, i32, i32) -> bool,
    scale: [i32; 3],
    air_d: i32,
    sign: i8,
    uu: i32,
    vv: i32,
    own: [u8; 4],
) -> ([u8; 4], [u8; 4]) {
    let width = scale[0].max(scale[2]).max(1);
    let full = (width as u32)
        .trailing_zeros()
        .min(crate::mesh::MAX_AO_WIDTH_LOG2);
    let mut widths = [full as u8; 4];
    if full == 0 {
        return (own, widths);
    }
    let mut ao = own;
    // How far the column at (z, x) stands past the air layer, in blocks,
    // counted away from the face over the rows that cover the cell's width
    // and no further: a riser taller than that shades the whole cell
    // already.
    let rise = |z: i32, x: i32| -> i32 {
        let cells = (width + scale[1] - 1) / scale[1];
        let mut n = 0;
        while n < cells && solid(x, air_d + n * sign as i32, z) {
            n += 1;
        }
        n * scale[1]
    };
    for (k, (cu, cv)) in [(0, 0), (1, 0), (1, 1), (0, 1)].iter().enumerate() {
        let su = if *cu == 1 { 1 } else { -1 };
        let sv = if *cv == 1 { 1 } else { -1 };
        let sides = [rise(uu + su, vv), rise(uu, vv + sv)];
        let diagonal = rise(uu + su, vv + sv);
        // The riser that casts this corner's shade: beside the edge if
        // there is one, diagonal only if it stands alone.
        let beside = sides[0].max(sides[1]);
        let riser = if beside > 0 { beside } else { diagonal };
        if riser == 0 {
            continue;
        }
        // Which of the three darken the corner over that band.
        let counts = |rise: i32| rise > 0;
        ao[k] = vertex_ao(counts(sides[0]), counts(sides[1]), counts(diagonal));
        // log2 of the band, to the nearer power of two: up only when the
        // riser is past the middle of the two, so a tie goes down.
        let mut band = 31 - (riser as u32).leading_zeros();
        if 2 * riser as u32 > 3 << band {
            band += 1;
        }
        widths[k] = full.saturating_sub(band) as u8;
    }
    (ao, widths)
}

/// The darkest a coarse wall's shade band is above its foot row
/// ([`wall_ao`]): two occluders, `vertex_ao(true, false, true)` -- the tread
/// and the corner of it. **It was one (the tread alone) in issue #423**, chosen
/// against a level 0 blind at chunk edges; against level 0 as #430 made it,
/// worst side per level 1.21 / 1.20 / 3.22 at two, against 1.70 / 2.26 / 3.41
/// at one (/255 per footprint and direction, measured, not derived).
const WALL_BAND_SHADE: u8 = 1;

/// A wall face cell's corner AO on a coarse lattice: `own` -- what
/// [`face_ao_of`] says of the cell itself -- with **the shade of the riser's
/// foot carried up the wall, as many rows as the riser is tall and no
/// further than the cell is wide** (issue #423).
///
/// At level 0 a riser is shaded along its foot, by the tread it stands on,
/// and a slope is a staircase: every step has a foot. A coarse riser `k`
/// blocks tall beside a cell `W` blocks wide stands for `min(k, W)` of those
/// steps -- the same count [`top_ao`] shades the tread by -- so
/// `min(k, W)` of its `k` rows are foot rows at level 0. Shaded along its one
/// foot only, a coarse wall came out lighter than its blocks: it kept 0.87
/// to 0.94 of its light where level 0's risers keep 0.80 to 0.84 (measured
/// by `crates/render/tests/lod_consistency`, levels 2 and 3 on slopes).
///
/// So each of the first `min(k, W)` rows of a riser keeps its own upper two
/// corners and takes for its lower two the foot row's, **no darker than one
/// occluder** ([`WALL_BAND_SHADE`], the tread itself) -- the foot row
/// included, when there is a row of band above it. Rows that agree merge,
/// and the band is drawn as one quad, one ramp from that shade to the open
/// top: the mean of one ramp over the band is the mean of a ramp on each of
/// its rows, which is what level 0 draws. (The *pattern* differs -- one long
/// ramp, not `min(k, W)` short ones -- as a coarse top's shade band does.) A
/// riser one row tall is its foot and nothing else, shaded as level 0
/// shades it.
///
/// **Chosen from measurement, not derived** (worst single footprint and
/// side direction of forty, /255, at levels 1, 2, 3; then level 3's meshed
/// triangles around the gate's ground eye, 325 thousand before issue #423):
///
/// | the band's lower corners | worst side, L1 / L2 / L3 | level 3 triangles |
/// |---|---|---|
/// | no band: the foot row alone | 1.13 / 1.71 / 3.05 | 641 k |
/// | the foot's own corners, carried up as they are | 0.71 / 1.99 / 2.48 | -- |
/// | no darker than the tread, the foot row apart | 0.89 / 1.58 / 2.11 | 620 k |
/// | **no darker than the tread, the foot row with it** | 1.29 / 1.53 / 2.25 | 541 k |
///
/// The foot's own corners are a little too dark carried up: what else stands
/// beside a foot's end shades one column of blocks, and a whole cell's width
/// of a coarse wall. Keeping the foot row apart is a little closer to level
/// 0 and one quad more on every riser; the lead chose the cheaper
/// (2026-11-20), since level 3's exact tops already cost it two thirds more
/// triangles.
///
/// A face above something other than its own riser -- an overhang, a cave
/// under the wall, the node's floor -- keeps `own`.
#[allow(clippy::too_many_arguments)]
fn wall_ao(
    solid_at: &impl Fn(i32, i32, i32) -> bool,
    scale: [i32; 3],
    (d, u, v): (usize, usize, usize),
    air_d: i32,
    sign: i8,
    (uu, vv): (i32, i32),
    own: [u8; 4],
) -> [u8; 4] {
    let width = scale[0].max(scale[2]);
    if width <= 1 || d == 1 {
        return own;
    }
    // The rows a band may reach above the foot, the foot's own included.
    let rows = (width + scale[1] - 1) / scale[1];
    // The sweep axis that is `y`, and the corners at the low end of it, in
    // `face_ao`'s order (0,0), (1,0), (1,1), (0,1).
    let (up, low) = if u == 1 {
        ((1, 0), [0, 3])
    } else {
        ((0, 1), [0, 1])
    };
    let solid = |behind: bool, down: i32| {
        let mut p = [0i32; 3];
        p[d] = if behind { air_d - sign as i32 } else { air_d };
        p[u] = uu - up.0 * down;
        p[v] = vv - up.1 * down;
        solid_at(p[0], p[1], p[2])
    };
    for down in 1..=rows {
        if solid(false, down) {
            // The tread: the foot is the row above it.
            let foot = down - 1;
            let at_foot = if foot == 0 {
                // The foot row itself: with the band, if the riser goes on
                // above it and the band has a second row to give it.
                let goes_on = rows > 1 && solid(true, -1) && !solid(false, -1);
                if !goes_on {
                    return own;
                }
                own
            } else {
                face_ao_of(solid_at, d, u, v, air_d, uu - up.0 * foot, vv - up.1 * foot)
            };
            let mut ao = own;
            for k in low {
                ao[k] = at_foot[k].max(WALL_BAND_SHADE);
            }
            return ao;
        }
        if !solid(true, down) {
            return own;
        }
    }
    own
}

/// The four corners of a merged quad on the plane `plane` along axis `d`,
/// spanning `w`×`h` cells in the (`u`,`v`) axes from (`i`,`j`) and facing
/// `sign`: each corner's lattice position and which side of the quad it is
/// on along `u` and `v` -- in the order the quad is wound. What an opaque
/// quad and a water quad have in common.
///
/// No tile coordinate: a corner's tile is where it stands
/// ([`Vertex::tile`]), **one tile per block** whatever the cell's width, so
/// a coarse face shows the tile at the size level 0 shows it and the sampler
/// picks the mip level 0 picks (`docs/PROPOSAL_LOD_TRANSITIONS.md` R4;
/// issue #423 -- one tile per *cell* drew the pattern 2^level times too
/// large, most of what changed on the ground when a node swapped levels,
/// #380).
fn quad_corners(
    d: usize,
    u: usize,
    v: usize,
    plane: i32,
    (i, j, w, h): (i32, i32, i32, i32),
    sign: i8,
) -> ([[i32; 3]; 4], [(bool, bool); 4]) {
    let mut base = [0i32; 3];
    base[d] = plane;
    base[u] = i;
    base[v] = j;
    let mut du = [0i32; 3];
    du[u] = w;
    let mut dv = [0i32; 3];
    dv[v] = h;

    let c0 = base;
    let c1 = [base[0] + du[0], base[1] + du[1], base[2] + du[2]];
    let c2 = [
        base[0] + du[0] + dv[0],
        base[1] + du[1] + dv[1],
        base[2] + du[2] + dv[2],
    ];
    let c3 = [base[0] + dv[0], base[1] + dv[1], base[2] + dv[2]];

    // (du × dv) points toward +d, so keep that order for +d faces and reverse for -d
    // faces to stay outward/CCW for back-face culling.
    // Which side of the quad each corner is on, along the sweep axes u and v.
    let (k0, k1, k2, k3) = ((false, false), (true, false), (true, true), (false, true));
    if sign == 1 {
        ([c0, c1, c2, c3], [k0, k1, k2, k3])
    } else {
        ([c0, c3, c2, c1], [k0, k3, k2, k1])
    }
}

/// Emit one merged quad on the plane `plane` along axis `d`, spanning `w`×`h` cells
/// in the (`u`,`v`) axes starting at (`i`,`j`), with orientation `sign` (±1), per-corner
/// AO `ao` (levels 0..=3, corner order c0..c3), and the `block` the quad belongs to
/// (resolved to a texture layer via `ctx`). `scale[axis]` multiplies that axis's grid
/// coordinate into local space (>1 for downsampled LOD meshes) -- always an integer, so
/// the result is always an exact lattice coordinate for the packed [`Vertex`] format.
#[allow(clippy::too_many_arguments)]
fn push_quad(
    mesh: &mut Mesh,
    d: usize,
    u: usize,
    v: usize,
    plane: i32,
    i: i32,
    j: i32,
    w: i32,
    h: i32,
    sign: i8,
    (ao, ao_width, light): ([u8; 4], [u8; 4], CornerLight),
    block: BlockId,
    ctx: &MeshContext,
    scale: [i32; 3],
    (morph, morph_level): (Morph, u32),
    parent: Option<(ParentLook, &ParentView)>,
) {
    let face = Face::from_axis_sign(d, sign);
    let tex_layer = ctx
        .registry
        .texture_for_face(block, face)
        .map(|name| (ctx.layer_of)(name))
        .unwrap_or(0);
    // A block that gives light shows that light itself, whatever reaches its
    // faces from outside (`docs/LIGHT.md` §6.4): a burning furnace is as
    // bright in a dark room as its fire, not as the air beside it.
    let glow = ctx.registry.light(block).1;

    let (verts, sides) = quad_corners(d, u, v, plane, (i, j, w, h), sign);
    // AO follows the corners' reorder for a -d face.
    let (vao, widths, light) = if sign == 1 {
        ([ao[0], ao[1], ao[2], ao[3]], ao_width, light)
    } else {
        (
            [ao[0], ao[3], ao[2], ao[1]],
            [ao_width[0], ao_width[3], ao_width[2], ao_width[1]],
            light.turned(),
        )
    };

    let start = mesh.vertices.len() as u32;
    // Where each corner is at full morph, in node-local blocks, and the
    // middle of the quad there: what the parent is read at (the colour
    // morph), each corner from a point just inside the quad.
    let at_full = |c: &[i32; 3]| -> [f32; 3] {
        [
            (c[0] * scale[0]) as f32,
            morph.target(c[1] * scale[1]) as f32,
            (c[2] * scale[2]) as f32,
        ]
    };
    let centre = verts.iter().map(at_full).fold([0.0f32; 3], |a, c| {
        [a[0] + c[0] / 4.0, a[1] + c[1] / 4.0, a[2] + c[2] / 4.0]
    });
    let corners = verts.iter().zip(vao).zip(widths).zip(sides).enumerate();
    for (k, (((c, a), width), (u_max, v_max))) in corners {
        let lit = light.at(k);
        let y = c[1] * scale[1];
        let vertex = Vertex::new(
            (c[0] * scale[0]) as u32,
            y as u32,
            (c[2] * scale[2]) as u32,
            a as u32,
            face,
            tex_layer,
        )
        .with_corner(u_max, v_max)
        .with_ao_width(width as u32)
        .with_sky(lit.sky.into(), lit.parent_sky.into());
        let vertex = if glow > 0 {
            vertex.with_block_light(glow.into(), true)
        } else {
            vertex.with_block_light(lit.block.into(), false)
        };
        // The level on every vertex, also on one that does not move: its
        // light turns into its parent's over that level's band, and so does
        // its colour where it has a parent's (`docs/LIGHT.md` §6.2). Level
        // 0's band is not a coarse node's.
        let vertex = vertex.with_morph(morph_level, (morph.target(y) - y) as f32);
        mesh.vertices.push(match parent {
            Some((look, faces)) => {
                let p = at_full(c);
                let toward = std::array::from_fn(|k| p[k] + 0.01 * (centre[k] - p[k]));
                vertex.with_parent(look.layer(), faces.openness_at(look, face, p, toward))
            }
            None => vertex,
        });
    }

    // Pick the diagonal that connects the two most-similar corners, so the darkened
    // corner doesn't bleed across the quad (the classic AO "flip" fix). Without it,
    // opposite-corner occlusion interpolates as an ugly gradient seam.
    // Cut along the diagonal that shade times light asks for
    // ([`seen`]): by the shade alone wherever the light is one.
    let bright = |k: usize| seen(vao[k], light.at(k));
    if bright(0) + bright(2) > bright(1) + bright(3) {
        mesh.indices.extend_from_slice(&[
            start + 1,
            start + 2,
            start + 3,
            start + 1,
            start + 3,
            start,
        ]);
    } else {
        mesh.indices
            .extend_from_slice(&[start, start + 1, start + 2, start, start + 2, start + 3]);
    }
}

/// §6.4 -- hide LOD seams with skirts, not stitching. Where a node meets a
/// neighbour at a different level the two don't sample the same lattice, so
/// a crack of background can show through at the boundary. Stitching (real
/// transition geometry matched to the neighbour's resolution) would need to
/// know the neighbour's level at mesh time, serialising a pipeline that's
/// deliberately parallel; a skirt instead just extends this node's own
/// border wall one more lattice cell downward, purely from data this node
/// already has. Applied to every horizontal border wall regardless of
/// level -- meshing has no way to know whether a given edge actually meets
/// a different level or a same-level neighbour (whose lattice already lines
/// up exactly, so its skirt is simply never visible) without a cross-node
/// lookup, which is exactly what this must not do.
///
/// `(w, h, sign, ao, block)` are `m`'s merged-quad shape and appearance,
/// already used for the real quad above; a skirt is that same wall, minus
/// its top cell of height/width, shifted down by one. Only a `d == 0` (X)
/// or `d == 2` (Z) wall sitting exactly on the node's own edge (`plane` is
/// `0` or `edge`, i.e. `dims[d]`) qualifies -- `d == 1` (a top/bottom face)
/// has no "downward" that would hide a horizontal-boundary crack. No-op
/// where the wall's own
/// bottom is already at the lattice floor (`i`/`j` == 0): nothing there to
/// extend into without a negative, unrepresentable coordinate, and a wall
/// reaching the floor has no gap to hide anyway.
///
/// **And no-op over any cell that already owns a face** (`has_own_face`,
/// the mask snapshotted before the merge loop consumed it). "Base above the
/// lattice floor" is not the same question as "there is a crack here". A
/// node's own border plane treats the outside as air, so *every* solid cell
/// on it emits a face; a material change (dirt over stone) splits the greedy
/// mask there, leaving the upper quad's base above the floor with the lower
/// material's own real face directly beneath it. Skirting into that cell
/// puts two coplanar, same-facing quads over it -- a z-fight that shows
/// in-game as two textures flickering through each other along a node
/// boundary. The cells below a quad are checked individually and the skirt
/// is emitted only over the contiguous runs that are genuinely uncovered,
/// so a wall that is part-exposed still gets a skirt where it needs one.
#[allow(clippy::too_many_arguments)]
fn push_skirt(
    mesh: &mut Mesh,
    d: usize,
    u: usize,
    v: usize,
    plane: i32,
    i: i32,
    j: i32,
    w: i32,
    h: i32,
    // `dims[d]`: the sweep axis's own extent, for the node-edge plane check
    // and for `outside`'s world-space coordinate one step past it.
    edge: i32,
    // `dims[u]`: this slice's mask row length (`greedy_mesh`'s `nu`), for
    // indexing `has_own_face` -- a different value from `edge` whenever the
    // lattice isn't cubic.
    stride: i32,
    m: MaskCell,
    ctx: &MeshContext,
    scale: [i32; 3],
    has_own_face: &[bool],
    may_be_solid: &impl Fn(i32, i32, i32) -> bool,
    morph_level: u32,
) {
    if d == 1 || (plane != 0 && plane != edge) {
        return;
    }

    // The strip of cells one step below the quad, in mask coordinates, and
    // the length of that strip. `d == 0` walls extend down the u axis (a
    // 1-by-run quad); `d == 2` walls extend down the v axis (run-by-1).
    if (d == 0 && i == 0) || (d != 0 && j == 0) {
        return;
    }
    let span = if d == 0 { h } else { w };
    let cell = |k: i32| -> usize {
        if d == 0 {
            ((j + k) * stride + (i - 1)) as usize
        } else {
            ((j - 1) * stride + (i + k)) as usize
        }
    };

    // The cell one step outside the chunk beside skirt cell `k`.
    let outside = |k: i32| {
        let mut g = [0i32; 3];
        g[d] = if plane == 0 { -1 } else { edge };
        if d == 0 {
            g[u] = i - 1;
            g[v] = j + k;
        } else {
            g[u] = i + k;
            g[v] = j - 1;
        }
        g
    };
    let wanted = |k: i32| {
        let g = outside(k);
        !has_own_face[cell(k)] && may_be_solid(g[0], g[1], g[2])
    };

    // Emit only over contiguous runs of cells that own no face of their own
    // and sit beside a neighbour that may be solid.
    let mut k = 0i32;
    while k < span {
        if !wanted(k) {
            k += 1;
            continue;
        }
        let start = k;
        while k < span && wanted(k) {
            k += 1;
        }
        let run = k - start;
        let (qi, qj, qw, qh) = if d == 0 {
            (i - 1, j + start, 1, run)
        } else {
            (i + start, j - 1, run, 1)
        };
        push_quad(
            mesh,
            d,
            u,
            v,
            plane,
            qi,
            qj,
            qw,
            qh,
            m.sign,
            (m.ao, m.ao_width, m.light),
            m.block,
            ctx,
            scale,
            (m.morph, morph_level),
            None,
        );
    }
}

/// Lay down `l`, a riser only the morph opens ([`LatentRiser`]): one cell
/// long, open (no shade), and with no height as built -- all four corners at
/// row `l.y` -- so that unmorphed it covers nothing. The morph lifts its top
/// edge to `l.t_top` and its foot to `l.t_bot`.
///
/// **It wears what its parent draws there** (the colour morph): one piece
/// per run of rows the parent draws alike ([`ParentView::look_up`]), each
/// in the parent's layer, its texture one tile a block at full morph -- the
/// tile coordinate runs `0` at the top edge to the piece's height at its
/// foot -- and carrying the parent's openness at its corners. With no
/// parent (or where the parent draws no such face) it wears its column's
/// block's side, in one piece, as before.
///
/// Its corners are marked latent (`Vertex::with_latent`): `mesh.wgsl`'s
/// crack seal pushes each corner a fraction of a pixel out of its quad, and
/// for these it scales the vertical push by the morph factor -- unmorphed the
/// riser stays flat rather than a sliver a tenth of a pixel tall, and
/// morphed its top edge overlaps the top face beside it as every riser's
/// does. (Pushing it the other way left a gap under the top face that rays
/// fell through: single pixels of sky in the first run of the study.)
#[allow(clippy::too_many_arguments)]
fn push_latent_riser(
    mesh: &mut Mesh,
    (d, u, v): (usize, usize, usize),
    plane: i32,
    (l, light): (LatentRiser, CellLight),
    ctx: &MeshContext,
    scale: [i32; 3],
    morph_level: u32,
    parent: Option<&ParentView>,
) {
    let face = Face::from_axis_sign(d, l.sign);
    // The runs of target rows the parent draws alike.
    let mut runs: Vec<(i32, i32, Option<ParentLook>)> = Vec::new();
    for t in l.t_bot..l.t_top.max(l.t_bot + 1) {
        let look = parent
            .filter(|_| l.morphs && l.t_top > l.t_bot)
            .and_then(|p| p.look_up(face, cell_centre(d, plane, l.seg, (t, t + 1), scale)));
        match runs.last_mut() {
            Some((_, end, last)) if *last == look => *end = t + 1,
            _ => runs.push((t, t + 1, look)),
        }
    }
    if l.t_top <= l.t_bot {
        runs = vec![(l.t_bot, l.t_top, None)];
    }
    // One row, then folded onto `l.y`: `[l.y - 1, l.y)` folded onto its top,
    // or on a node's floor `[0, 1)` folded onto its foot. In an x slice the
    // rows run along u, in a z slice along v.
    let row = if l.y >= 1 { l.y - 1 } else { l.y };
    let (i, j) = if d == 0 { (row, l.seg) } else { (l.seg, row) };
    for (bot, top, look) in runs {
        let start = mesh.vertices.len();
        push_quad(
            mesh,
            d,
            u,
            v,
            plane,
            i,
            j,
            1,
            1,
            l.sign,
            ([3; 4], [0; 4], CornerLight::flat(light)),
            l.block,
            ctx,
            scale,
            (Morph::Static, morph_level),
            None,
        );
        let y = (l.y * scale[1]) as u32;
        let upper = ((row + 1) * scale[1]) as u32;
        let corners: Vec<[f32; 3]> = mesh.vertices[start..]
            .iter()
            .map(|vx| {
                let t = if vx.y() == upper { top } else { bot };
                [vx.x() as f32, t as f32, vx.z() as f32]
            })
            .collect();
        let centre = corners.iter().fold([0.0f32; 3], |a, c| {
            [a[0] + c[0] / 4.0, a[1] + c[1] / 4.0, a[2] + c[2] / 4.0]
        });
        for (vertex, at) in mesh.vertices[start..].iter_mut().zip(&corners) {
            let is_top = vertex.y() == upper;
            let delta = if is_top { top } else { bot } as f32 - l.y as f32;
            // Its tile counts the rows the morph gives it (`Vertex::tile`):
            // one a block from its top at full morph down to its foot.
            let mut out = vertex
                .with_y(y)
                .with_latent(true)
                .with_morph(morph_level, delta);
            if let (Some(look), Some(p)) = (look, parent) {
                let toward = std::array::from_fn(|k| at[k] + 0.01 * (centre[k] - at[k]));
                out = out
                    .with_tex_layer(look.layer())
                    .with_parent(look.layer(), p.openness_at(look, face, *at, toward));
            }
            *vertex = out;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::{DropRule, Faces, Interact, Material, Shape};

    /// Each corner's tile counted from the quad's lowest, so from 0 up to
    /// the quad's extent in tiles: the numbers a vertex stored before its
    /// tile was worked out from where it stands ([`Vertex::tile`],
    /// `docs/LIGHT.md` §6.2), which the hashes pinned below were taken over
    /// and which say how many tiles a quad spans, and which way they run.
    fn tiles_from_the_corner(quad: &[Vertex]) -> Vec<(u32, u32)> {
        let lowest = |of: fn((i32, i32)) -> i32| quad.iter().map(|v| of(v.tile())).min();
        let (u0, v0) = (lowest(|t| t.0).unwrap_or(0), lowest(|t| t.1).unwrap_or(0));
        quad.iter()
            .map(|v| ((v.tile().0 - u0) as u32, (v.tile().1 - v0) as u32))
            .collect()
    }

    /// Deterministic FNV-1a-based hash of a mesh's full vertex content (every
    /// public accessor -- position, ao, face, texture layer, tile uv, corner
    /// bits, node index) and its index buffer, in order. Used only to pin
    /// mesher *output* across the R1a refactor (per-axis sizes/scale) without
    /// duplicating the mesher itself as a "reference implementation" (which
    /// `ARCHITECTURE.md` Rule 5 forbids) -- deliberately not `DefaultHasher`,
    /// whose algorithm is unspecified and may change across Rust versions.
    fn mesh_hash(mesh: &Mesh) -> u64 {
        let mut h: u64 = 0xcbf29ce484222325;
        let mut mix_u32 = |word: u32| {
            for byte in word.to_le_bytes() {
                h ^= byte as u64;
                h = h.wrapping_mul(0x100000001b3);
            }
        };
        for quad in mesh.vertices.chunks(4) {
            for (v, (tile_u, tile_v)) in quad.iter().zip(tiles_from_the_corner(quad)) {
                mix_u32(v.x());
                mix_u32(v.y());
                mix_u32(v.z());
                mix_u32(v.ao());
                mix_u32(v.face() as u32);
                mix_u32(v.tex_layer());
                mix_u32(tile_u);
                mix_u32(tile_v);
                mix_u32(v.corner().0 as u32);
                mix_u32(v.corner().1 as u32);
                mix_u32(v.node_index());
            }
        }
        for &i in &mesh.indices {
            mix_u32(i);
        }
        h
    }

    /// **R1a equivalence.** These hashes were computed on `main` (commit
    /// `cfba97d`, before this refactor) by a throwaway test that printed
    /// `mesh_hash` for each fixture below -- see the PR description for the
    /// exact values and how they were produced. Pinning them here is how a
    /// pure internal refactor (per-axis `greedy_mesh`/`push_quad`/
    /// `push_skirt`, called with cubic sizes and uniform scale everywhere
    /// today) is proven to leave every public entry point's output
    /// byte-for-byte unchanged, per `ARCHITECTURE.md` Rule 6 -- without
    /// keeping a second "reference" mesher around (Rule 5) to compare against.
    ///
    /// **The three scaled fixtures were re-pinned for issue #423** (the two
    /// `build_mesh_lod` hashes and the staircase at LOD 1), on purpose: a face
    /// of a cell wider than a block now tiles its texture per block and
    /// shades its top by the height of the riser beside it, so a scaled
    /// mesh's UVs and AO-width bits changed. Every `scale = 1` hash here is
    /// untouched, which is what says level 0's mesh is still byte for byte
    /// what it was.
    #[test]
    fn r1a_refactor_is_byte_identical_to_pre_refactor_main() {
        let registry = registry();
        let c = ctx(&registry);

        let mut diagonal = empty();
        for x in 0..16 {
            for z in 0..16 {
                for y in 0..16 {
                    if (x * 7 + y * 3 + z * 5) % 11 < 4 || y < (x + z) % 5 {
                        set(&mut diagonal, x, y, z);
                    }
                }
            }
        }
        assert_eq!(
            mesh_hash(&diagonal.build_mesh(&c)),
            0x8ceb4cb55432cc0f,
            "build_mesh on a varied-fill chunk"
        );
        assert_eq!(
            mesh_hash(&diagonal.build_mesh_lod(&c, 1)),
            0x694b48d581d285d2,
            "build_mesh_lod(1) on the same chunk"
        );
        assert_eq!(
            mesh_hash(&diagonal.build_mesh_lod(&c, 2)),
            0x19bef5a34d9cdfe5,
            "build_mesh_lod(2) on the same chunk"
        );

        let mut single = empty();
        set(&mut single, 5, 5, 5);
        assert_eq!(
            mesh_hash(&single.build_mesh(&c)),
            0xd02c10334228a6a5,
            "a single interior block"
        );

        let full = uniform(BlockId::STONE);
        assert_eq!(
            mesh_hash(&full.build_mesh(&c)),
            0x02e97074fda4f5e5,
            "a fully solid chunk"
        );
        assert_eq!(
            mesh_hash(&full.build_mesh_occluded(&c, |x, _, _| x == 16)),
            0x21283f1910f67b87,
            "a fully solid chunk with one border face occluded"
        );

        let skirt_fixture = Chunk::from_fn(|x, y, _| {
            if x == 0 && y >= 8 {
                BlockId::STONE
            } else {
                BlockId::AIR
            }
        });
        assert_eq!(
            mesh_hash(&skirt_fixture.build_mesh(&c)),
            0xe26da51221c6ad87,
            "build_mesh (default: may_be_solid everywhere) on the skirt fixture"
        );
        assert_eq!(
            mesh_hash(&skirt_fixture.build_mesh_with_neighbours(
                &c,
                |_, _, _| false,
                |_, _, _| true
            )),
            0xe26da51221c6ad87,
            "skirt fixture beside a neighbour that may be solid"
        );
        assert_eq!(
            mesh_hash(&skirt_fixture.build_mesh_with_neighbours(
                &c,
                |_, _, _| false,
                |_, _, _| false
            )),
            0x9254398ef69c95c5,
            "skirt fixture beside open air -- no skirt"
        );

        let two_materials = two_material_registry();
        let stone = two_materials.id_of("cubara:stone").unwrap();
        let dirt = two_materials.id_of("cubara:dirt").unwrap();
        let two_mat_chunk = Chunk::from_fn(|x, _, _| if x < 8 { stone } else { dirt });
        let layer_of = |name: &str| if name == "stone" { 0 } else { 1 };
        let mesh_ctx = MeshContext {
            registry: &two_materials,
            layer_of: &layer_of,
        };
        assert_eq!(
            mesh_hash(&two_mat_chunk.build_mesh(&mesh_ctx)),
            0xe8cfeb383a60bc85,
            "two adjacent materials, each its own texture layer"
        );

        let staircase = Chunk::from_fn(|x, y, _| {
            if (y as i32) <= x as i32 {
                BlockId::STONE
            } else {
                BlockId::AIR
            }
        });
        assert_eq!(
            mesh_hash(&staircase.build_mesh(&c)),
            0x44a5f6a24a7c5e45,
            "a diagonal staircase"
        );
        assert_eq!(
            mesh_hash(&staircase.build_mesh_lod(&c, 1)),
            0x6f0b304194a67a25,
            "the staircase at LOD 1"
        );
    }

    /// `greedy_mesh` on a genuinely anisotropic lattice -- 4×8×4 cells, with a
    /// scale of [2, 1, 2] -- is what R1b needs this refactor *for* (a level-1
    /// node with v=1 cells would be 16 wide/deep by 32 tall at scale
    /// [2,1,2]'s shape, just bigger). One solid cell, away from every lattice
    /// edge so no skirt complicates the picture, must still produce exactly
    /// six unmerged faces, each at the block-space extent its axis's own
    /// scale implies -- not the other axes'.
    #[test]
    fn a_non_cubic_lattice_scales_each_axis_independently() {
        let registry = registry();
        let c = ctx(&registry);
        let dims = [4, 8, 4];
        let scale = [2, 1, 2];
        // The one solid cell, at grid (1, 3, 1) -- interior on every axis, so
        // push_skirt's "sits on the node's own edge" check never fires here.
        let mesh = greedy_mesh(
            dims,
            scale,
            |x, y, z| {
                if (x, y, z) == (1, 3, 1) {
                    BlockId::STONE
                } else {
                    BlockId::AIR
                }
            },
            |_, _, _| false,
            |_, _, _| true,
            &c,
        );
        assert_eq!(mesh.triangle_count(), 12, "6 unmerged faces, no skirts");

        // Expected world-space box: grid [1,2]×[3,4]×[1,2] scaled per axis.
        let (expect_min, expect_max) = ([2.0, 3.0, 2.0], [4.0, 4.0, 4.0]);
        let (min, max) = bounds(&mesh);
        assert_eq!(
            (min, max),
            (expect_min, expect_max),
            "x and z (scale 2) must span twice the cell count that y (scale 1) does"
        );

        // Per-face extents: an x/z-facing quad is 1×1 block in its scaled
        // (y,z)/(x,y) plane; a y-facing quad is 2×2 blocks in its scaled
        // (z,x) plane -- exactly what scale=[2,1,2] on a 1-cell quad implies.
        for quad in mesh.vertices.as_chunks::<4>().0 {
            let face = quad[0].face();
            let (xs, ys, zs): (Vec<u32>, Vec<u32>, Vec<u32>) = (
                quad.iter().map(|v| v.x()).collect(),
                quad.iter().map(|v| v.y()).collect(),
                quad.iter().map(|v| v.z()).collect(),
            );
            let span = |vals: &[u32]| vals.iter().max().unwrap() - vals.iter().min().unwrap();
            let (sx, sy, sz) = (span(&xs), span(&ys), span(&zs));
            match face {
                Face::PosX | Face::NegX => assert_eq!((sx, sy, sz), (0, 1, 2), "{face:?}"),
                Face::PosY | Face::NegY => assert_eq!((sx, sy, sz), (2, 0, 2), "{face:?}"),
                Face::PosZ | Face::NegZ => assert_eq!((sx, sy, sz), (2, 1, 0), "{face:?}"),
            }
        }
    }

    /// R1c (decision 5): a top/bottom face's vertices carry log2 of the
    /// *horizontal* cell width (`scale[u].max(scale[v])` for a `d == 1`
    /// sweep) in `ao_width_log2` -- a wall's vertices carry 0, unscaled,
    /// since the proposal only asks for top-face scaling. This is the one
    /// place that proves the mesher actually *writes* the bit T3
    /// (`cubara-render`'s `a_coarse_node_averages_like_its_blocks`) assumes
    /// is there -- T3 itself computes its own expected width from the
    /// node's `step_h` directly and never reads a real vertex's packed
    /// bits, so a `push_quad` that computed the right AO levels but forgot
    /// to call `with_ao_width` (or called it with the wrong axis) would
    /// pass T3 and still ship broken bits to the shader. This test is what
    /// closes that gap.
    #[test]
    fn push_quad_writes_ao_width_log2_for_top_faces_only() {
        let registry = registry();
        let c = ctx(&registry);
        let dims = [4, 8, 4];
        let scale = [4, 1, 4]; // horizontal width 4 => log2 = 2
        let mesh = greedy_mesh(
            dims,
            scale,
            |x, y, z| {
                if (x, y, z) == (1, 3, 1) {
                    BlockId::STONE
                } else {
                    BlockId::AIR
                }
            },
            |_, _, _| false,
            |_, _, _| true,
            &c,
        );
        assert_eq!(mesh.triangle_count(), 12, "6 unmerged faces, no skirts");
        for quad in mesh.vertices.as_chunks::<4>().0 {
            let face = quad[0].face();
            let expect = match face {
                Face::PosY | Face::NegY => 2,
                _ => 0,
            };
            for v in quad {
                assert_eq!(v.ao_width_log2(), expect, "{face:?}");
            }
        }
    }

    /// `push_skirt` takes two different lattice extents now: `edge`
    /// (`dims[d]`, the sweep axis's own length, for the node-boundary check)
    /// and `stride` (`dims[u]`, the mask's row length, for indexing
    /// `has_own_face`). On a cubic chunk those are always equal, so a bug
    /// that passes one where the other belongs is invisible there -- this
    /// fixture only tells the difference because `dims = [4, 8, 4]` makes
    /// `dims[0] = 4` (the x-sweep's edge) and `dims[1] = 8` (its u-axis
    /// stride, since u = y for a d = 0 wall) genuinely different numbers.
    #[test]
    fn a_skirt_on_a_non_cubic_lattice_uses_the_sweep_axis_extent_not_the_slice_stride() {
        let registry = registry();
        let c = ctx(&registry);
        let dims = [4, 8, 4];
        // Solid at the +x border (x == dims[0] - 1 == 3) from y >= 4 up: a
        // border wall whose base sits above the lattice floor, on the *high*
        // edge (plane == dims[0], not 0) -- the case that needs the sweep
        // axis's true extent, not the mask's row length, to even be
        // recognised as a node-edge wall.
        let mesh = greedy_mesh(
            dims,
            [1, 1, 1],
            |x, y, z| {
                if x == 3 && (4..8).contains(&y) && (0..4).contains(&z) {
                    BlockId::STONE
                } else {
                    BlockId::AIR
                }
            },
            |_, _, _| false,
            |_, _, _| true,
            &c,
        );
        let skirt_quads: Vec<_> = mesh
            .vertices
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|q| {
                q.iter().all(|v| v.face() == Face::PosX)
                    && q.iter().map(|v| v.y()).min() == Some(3)
                    && q.iter().map(|v| v.y()).max() == Some(4)
            })
            .collect();
        assert_eq!(
            skirt_quads.len(),
            1,
            "expected one merged skirt quad below the +x wall, got {}",
            skirt_quads.len()
        );
        let q = skirt_quads[0];
        assert_eq!(q.iter().map(|v| v.z()).min(), Some(0), "full z run, start");
        assert_eq!(q.iter().map(|v| v.z()).max(), Some(4), "full z run, end");
    }

    /// **A quad is cut along the diagonal its light asks for**, not its
    /// shade alone (`docs/LIGHT.md` §6.1): a block alone in the air has a top
    /// with no shade at all, cut the way every flat quad is. With light that
    /// brightens two opposite corners it is cut through those, as a shaded
    /// quad is cut through its two open corners; brightening the other two
    /// leaves the cut where it was. A triangle interpolates along its edges:
    /// cut the other way, a bright corner bleeds a ridge across the face.
    #[test]
    fn a_quad_is_cut_by_its_light_as_by_its_shade() {
        let registry = registry();
        let c = ctx(&registry);
        let mut chunk = empty();
        set(&mut chunk, 5, 5, 5);
        // The first of the top face's six indices, counted from its first
        // corner: 0 as every flat quad is cut, 1 cut the other way.
        let cut = |light: MeshLight| {
            let mesh = chunk
                .build_mesh_lit(
                    &c,
                    |_, _, _| false,
                    |_, _, _| true,
                    |_, _, _| false,
                    |_, _, _| Beside::Open,
                    None,
                    light,
                )
                .opaque;
            let top = mesh
                .quads()
                .position(|quad| quad[0].face() == Face::PosY)
                .expect("a top") as u32;
            let first = mesh
                .indices
                .iter()
                .find(|&&i| i / 4 == top)
                .expect("its triangles");
            (*first - 4 * top, mesh.vertices[4 * top as usize].sky())
        };
        // Level 3 everywhere, and 15 in two cells that touch the top's
        // corners diagonally: the two at opposite corners, or the other two.
        let lit = |same: bool| {
            move |x: i32, y: i32, z: i32| {
                let bright = y == 6 && (x - 5).abs() == 1 && ((x - 5) == (z - 5)) == same;
                let sky = if bright && (z - 5).abs() == 1 { 15 } else { 3 };
                Some(CellLight {
                    sky,
                    parent_sky: sky,
                    block: 0,
                })
            }
        };
        assert_eq!(cut(MeshLight::FULL), (0, 15), "in full light");
        // The mean of three cells at 3 and one at 15 is 6.
        let covered = |_: i32, _: i32, _: i32| CellLight::DARK;
        let (ends, sides) = (lit(true), lit(false));
        let ends = MeshLight::Cells {
            cell: &ends,
            covered: &covered,
        };
        let sides = MeshLight::Cells {
            cell: &sides,
            covered: &covered,
        };
        assert_eq!(cut(ends), (1, 6), "bright ends");
        assert_eq!(cut(sides), (0, 3), "bright sides");
    }

    /// **A face the neighbour covers is lit as it is told** (`docs/LIGHT.md`
    /// §6.1, as built): a block on the chunk's side whose neighbour is rock
    /// keeps its face for a neighbour at another level of detail, and that
    /// face has no open cell in front of it to take its light from. It is
    /// asked for by the place of that cell, once, and is not black.
    #[test]
    fn a_face_its_neighbour_covers_takes_the_light_it_is_told() {
        let registry = registry();
        let c = ctx(&registry);
        let mut chunk = empty();
        let last = Chunk::SIZE - 1;
        set(&mut chunk, last, 5, 5);
        // Daylight everywhere inside, rock beyond the side.
        let cell = |x: i32, _: i32, _: i32| (x < Chunk::SIZE as i32).then_some(CellLight::FULL);
        let covered = |x: i32, y: i32, z: i32| {
            assert_eq!([x, y, z], [Chunk::SIZE as i32, 5, 5], "the cell in front");
            CellLight {
                sky: 9,
                parent_sky: 11,
                block: 0,
            }
        };
        let mesh = chunk
            .build_mesh_lit(
                &c,
                |_, _, _| false,
                |_, _, _| true,
                |_, _, _| true,
                |_, _, _| Beside::Open,
                None,
                MeshLight::Cells {
                    cell: &cell,
                    covered: &covered,
                },
            )
            .opaque;
        let side = mesh
            .quads()
            .find(|quad| quad[0].face() == Face::PosX)
            .expect("the face on the chunk's side");
        for v in side {
            assert_eq!((v.sky(), v.parent_sky()), (9, 11));
        }
        let top = mesh
            .quads()
            .find(|quad| quad[0].face() == Face::PosY)
            .expect("a top");
        assert!(
            top.iter().all(|v| v.sky() == 15),
            "the open faces are as they were"
        );
    }

    /// **A block that gives light shows that light on its own faces**
    /// (`docs/LIGHT.md` §6.4): its corners carry its own level and say that
    /// they glow, whatever light the air beside them has; the faces of any
    /// other block carry the light that reaches them, and do not.
    #[test]
    fn a_block_that_gives_light_shows_it_on_its_own_faces() {
        let material = |name: &str, emits: u8| {
            (
                std::path::PathBuf::from(format!("{name}.ron")),
                Material {
                    pass: Default::default(),
                    name: format!("cubara:{name}"),
                    solid: true,
                    faces: Faces::All(name.to_string()),
                    shapes: vec![Shape::Full],
                    drops: DropRule::SameName,
                    requires_tier: 0,
                    hardness: Some(1),
                    tool: None,
                    interact: Interact::None,
                    wood: crate::Wood::None,
                    sapling_of: None,
                    light: None,
                    emits,
                },
            )
        };
        let registry =
            BlockRegistry::from_materials(vec![material("lamp", 13), material("rock", 0)])
                .expect("fixture registry is valid");
        let c = ctx(&registry);
        let mut chunk = empty();
        chunk.set(5, 5, 5, registry.id_of("cubara:lamp").expect("the lamp"));
        chunk.set(8, 5, 5, registry.id_of("cubara:rock").expect("the rock"));
        // A dark room with a little lamp light in the air, the same all over.
        let air = CellLight {
            sky: 0,
            parent_sky: 0,
            block: 4,
        };
        let cell = |_: i32, _: i32, _: i32| Some(air);
        let covered = |_: i32, _: i32, _: i32| CellLight::DARK;
        let mesh = chunk
            .build_mesh_lit(
                &c,
                |_, _, _| false,
                |_, _, _| true,
                |_, _, _| true,
                |_, _, _| Beside::Open,
                None,
                MeshLight::Cells {
                    cell: &cell,
                    covered: &covered,
                },
            )
            .opaque;
        let (mut lamp, mut rock) = (0, 0);
        for quad in mesh.quads() {
            let is_lamp = quad.iter().all(|v| v.x() <= 6);
            for v in quad {
                if is_lamp {
                    assert_eq!(
                        (v.block_light(), v.glows()),
                        (13, true),
                        "the lamp's own face"
                    );
                } else {
                    assert_eq!((v.block_light(), v.glows()), (4, false), "a face it lights");
                }
            }
            *if is_lamp { &mut lamp } else { &mut rock } += 1;
        }
        assert_eq!((lamp, rock), (6, 6), "six faces each");
    }

    fn empty() -> Chunk {
        Chunk {
            storage: ChunkStorage::Uniform(BlockId::AIR),
        }
    }

    fn uniform(id: BlockId) -> Chunk {
        Chunk {
            storage: ChunkStorage::Uniform(id),
        }
    }

    fn set(chunk: &mut Chunk, x: usize, y: usize, z: usize) {
        chunk.set(x, y, z, BlockId::STONE);
    }

    /// A registry with a single solid material -- air (0) plus one other
    /// material sorts to id 1, matching `BlockId::STONE`. Meshing tests only
    /// care about solid-vs-air, not registry mechanics (that's
    /// `registry::tests`), so this is the minimal fixture that makes
    /// `BlockId::STONE` solid.
    fn registry() -> BlockRegistry {
        BlockRegistry::from_materials(vec![(
            std::path::PathBuf::from("test-fixture.ron"),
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
        )])
        .expect("fixture registry is valid")
    }

    /// Every texture name maps to layer 0 -- these tests are about geometry,
    /// not texturing (that's `mesh::tests` and the render crate).
    fn zero_layer(_: &str) -> u32 {
        0
    }

    fn ctx(registry: &BlockRegistry) -> MeshContext<'_> {
        MeshContext {
            registry,
            layer_of: &zero_layer,
        }
    }

    fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    }

    fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
        [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
    }

    fn position(v: Vertex) -> [f32; 3] {
        [v.x() as f32, v.y() as f32, v.z() as f32]
    }

    /// Faces on each of the six border planes, by outward direction.
    fn border_faces(mesh: &Mesh) -> [usize; 6] {
        let n = Chunk::SIZE as u32;
        let mut count = [0; 6];
        for quad in mesh.vertices.chunks(4) {
            let f = quad[0].face();
            let on = |k: fn(Vertex) -> u32, at: u32| quad.iter().all(|&v| k(v) == at);
            let hit = match f {
                Face::PosX => on(Vertex::x, n),
                Face::NegX => on(Vertex::x, 0),
                Face::PosY => on(Vertex::y, n),
                Face::NegY => on(Vertex::y, 0),
                Face::PosZ => on(Vertex::z, n),
                Face::NegZ => on(Vertex::z, 0),
            };
            if hit {
                count[f as usize] += 1;
            }
        }
        count
    }

    /// Every corner knows which side of its quad it is on, along the face's
    /// two in-plane axes -- what `mesh.wgsl` moves it out by to seal
    /// T-junction cracks. A wrong bit would move a corner *into* its quad and
    /// open the crack wider instead.
    #[test]
    fn every_corner_knows_which_side_of_its_quad_it_is_on() {
        let registry = registry();
        let mut chunk = empty();
        for x in 0..16 {
            for z in 0..16 {
                for y in 0..16 {
                    if (x * 7 + y * 3 + z * 5) % 11 < 4 || y < (x + z) % 5 {
                        set(&mut chunk, x, y, z);
                    }
                }
            }
        }
        for mesh in [
            chunk.build_mesh(&ctx(&registry)),
            chunk.build_mesh_lod(&ctx(&registry), 1),
        ] {
            assert!(!mesh.vertices.is_empty());
            // The mesher writes four corners per quad, in order.
            for quad in mesh.vertices.chunks(4) {
                let d = quad[0].face() as usize / 2;
                for (axis, which) in [((d + 1) % 3, 0), ((d + 2) % 3, 1)] {
                    let at = |v: &Vertex| [v.x(), v.y(), v.z()][axis];
                    let max = quad.iter().map(at).max().unwrap();
                    assert!(quad.iter().any(|v| at(v) != max), "a quad with no width");
                    for v in quad {
                        let side = [v.corner().0, v.corner().1][which];
                        assert_eq!(side, at(v) == max, "{:?} axis {axis}", v.face());
                    }
                }
            }
        }
    }

    #[test]
    fn a_mesh_comes_grouped_by_the_way_its_faces_point() {
        // A renderer skips a whole direction's index range when the camera is
        // behind it, trusting two things: that the range holds only faces of
        // that direction, and that each one really is turned that way -- its
        // winding, which back-face culling goes by, agreeing with its label.
        let registry = registry();
        let mut chunk = empty();
        for x in 0..16 {
            for z in 0..16 {
                for y in 0..16 {
                    if (x * 7 + y * 3 + z * 5) % 11 < 4 || y < (x + z) % 5 {
                        set(&mut chunk, x, y, z);
                    }
                }
            }
        }
        for mesh in [
            chunk.build_mesh(&ctx(&registry)),
            chunk.build_mesh_lod(&ctx(&registry), 1),
        ] {
            assert!(mesh.is_grouped_by_face(), "{:?}", mesh.face_indices);
            assert!(
                mesh.face_indices.iter().all(|&n| n > 0),
                "the fixture should have faces every way: {:?}",
                mesh.face_indices
            );
            let mut start = 0usize;
            for (k, &count) in mesh.face_indices.iter().enumerate() {
                let face = Face::DRAW_ORDER[k];
                for tri in mesh.indices[start..start + count as usize].chunks(3) {
                    let [a, b, c] = [0, 1, 2].map(|i| mesh.vertices[tri[i] as usize]);
                    assert!([a, b, c].iter().all(|v| v.face() == face));
                    let normal =
                        cross(sub(position(b), position(a)), sub(position(c), position(a)));
                    let along: f32 = normal.iter().zip(face.normal()).map(|(n, f)| n * f).sum();
                    assert!(along > 0.0, "a {face:?} triangle wound the other way");
                }
                start += count as usize;
            }
        }
    }

    #[test]
    fn a_border_covered_by_its_neighbour_has_no_face() {
        let chunk = uniform(BlockId::STONE);
        let registry = registry();
        let open = chunk.build_mesh(&ctx(&registry));
        assert_eq!(border_faces(&open), [1; 6], "one merged wall per side");

        // Covered only beyond +x: exactly that wall goes, nothing else moves.
        let covered = chunk.build_mesh_occluded(&ctx(&registry), |x, _, _| x == 16);
        assert_eq!(border_faces(&covered), [0, 1, 1, 1, 1, 1]);
        // Covered everywhere: a solid chunk inside solid rock is nothing at all.
        let buried = chunk.build_mesh_occluded(&ctx(&registry), |_, _, _| true);
        assert!(
            buried.vertices.is_empty(),
            "{} vertices",
            buried.vertices.len()
        );
    }

    /// **A face is shaded by the blocks across the chunk's border as by the
    /// ones inside it** (issue #430): a pillar standing in the neighbour
    /// chunk, beside a floor's edge, darkens the corners of the floor next to
    /// it -- and nothing else moves.
    #[test]
    fn ambient_occlusion_reads_the_neighbour_across_the_border() {
        let registry = registry();
        let mut chunk = empty();
        for x in 0..16 {
            for z in 0..16 {
                for y in 0..8 {
                    set(&mut chunk, x, y, z);
                }
            }
        }
        let mesh_with = |outside: &dyn Fn(i32, i32, i32) -> bool| {
            chunk
                .build_mesh_morph(
                    &ctx(&registry),
                    |_, _, _| false,
                    |_, _, _| true,
                    outside,
                    |_, _, _| Beside::Open,
                    None,
                )
                .opaque
        };
        let tops = |m: &Mesh| -> Vec<(i32, i32, u32)> {
            m.vertices
                .iter()
                .filter(|v| v.face() == Face::PosY)
                .map(|v| (v.x() as i32, v.z() as i32, v.ao()))
                .collect()
        };
        let alone = mesh_with(&|_, _, _| false);
        assert!(
            tops(&alone).iter().all(|t| t.2 == 3),
            "an open floor is fully lit"
        );
        // A pillar one block outside the -x edge, level with the air above
        // the floor, at z = 5.
        let pillar = mesh_with(&|x, y, z| x == -1 && y == 8 && z == 5);
        assert_ne!(tops(&pillar), tops(&alone), "the neighbour was not read");
        let dark: Vec<_> = tops(&pillar).into_iter().filter(|t| t.2 < 3).collect();
        assert!(!dark.is_empty());
        assert!(
            dark.iter().all(|t| t.0 == 0 && (5..=6).contains(&t.1)),
            "only the floor's corners beside the pillar darken: {dark:?}"
        );
        // And what the neighbour holds below the floor's plane is not an
        // occluder of it.
        let below = mesh_with(&|x, y, _| x == -1 && y < 8);
        assert_eq!(tops(&below), tops(&alone));
    }

    /// A covered cell is only covered where it covers: half a border.
    #[test]
    fn only_the_covered_part_of_a_border_is_dropped() {
        let chunk = uniform(BlockId::STONE);
        let registry = registry();
        let half = chunk.build_mesh_occluded(&ctx(&registry), |x, y, _| x == -1 && y < 8);
        let minus_x: Vec<Vertex> = half
            .vertices
            .iter()
            .copied()
            .filter(|v| v.face() == Face::NegX)
            .collect();
        assert!(!minus_x.is_empty(), "the uncovered half lost its face");
        assert!(
            minus_x.iter().all(|v| v.y() >= 8),
            "a face was left on the covered half"
        );
    }

    /// Covering is about hiding *this* chunk's faces. It must never invent one
    /// where the inside is air, nor let the outside's solid cell show a face.
    #[test]
    fn covering_never_adds_a_face() {
        let registry = registry();
        let mut chunk = empty();
        set(&mut chunk, 5, 5, 5);
        let open = chunk.build_mesh(&ctx(&registry));
        let covered = chunk.build_mesh_occluded(&ctx(&registry), |_, _, _| true);
        assert_eq!(
            open.vertices.len(),
            covered.vertices.len(),
            "an interior block is untouched"
        );
        assert!(empty()
            .build_mesh_occluded(&ctx(&registry), |_, _, _| true)
            .vertices
            .is_empty());
    }

    /// A skirt covers a crack below a border wall. Laying one over a border
    /// cell whose face was dropped as covered would put back hidden geometry.
    #[test]
    fn no_skirt_is_laid_over_a_covered_border() {
        let registry = registry();
        // A border wall at x = 0 from y = 8 up, air below -- the shape a skirt
        // extends down over -- and everything below also covered.
        let chunk = Chunk::from_fn(|x, y, _| {
            if x == 0 && y >= 8 {
                BlockId::STONE
            } else {
                BlockId::AIR
            }
        });
        let open = chunk.build_mesh(&ctx(&registry));
        let skirted = |m: &Mesh| {
            m.vertices
                .iter()
                .filter(|v| v.face() == Face::NegX && v.y() < 8)
                .count()
        };
        assert!(skirted(&open) > 0, "the fixture has no skirt to test");
        let covered = chunk.build_mesh_occluded(&ctx(&registry), |x, _, _| x == -1);
        assert_eq!(skirted(&covered), 0, "a skirt over a covered wall");
    }

    /// A skirt closes a crack against a neighbour that might be solid beside
    /// it. Beside a neighbour that is air whatever its level of detail, there
    /// is nothing to close, and the skirt would hang in the open -- over a cave,
    /// a strip in the ceiling.
    #[test]
    fn a_skirt_is_laid_only_beside_a_neighbour_that_may_be_solid() {
        let registry = registry();
        let chunk = Chunk::from_fn(|x, y, _| {
            if x == 0 && y >= 8 {
                BlockId::STONE
            } else {
                BlockId::AIR
            }
        });
        let skirted = |m: &Mesh| {
            m.vertices
                .iter()
                .filter(|v| v.face() == Face::NegX && v.y() < 8)
                .count()
        };
        let beside_rock =
            chunk.build_mesh_with_neighbours(&ctx(&registry), |_, _, _| false, |_, _, _| true);
        assert!(
            skirted(&beside_rock) > 0,
            "no skirt where the neighbour may be solid"
        );
        let beside_air =
            chunk.build_mesh_with_neighbours(&ctx(&registry), |_, _, _| false, |_, _, _| false);
        assert_eq!(skirted(&beside_air), 0, "a skirt hanging beside open air");
        // Only the row it is asked about: solid beside rows 0..4 alone still
        // gets a skirt, since the skirt row below the wall is row 7.
        let only_low =
            chunk.build_mesh_with_neighbours(&ctx(&registry), |_, _, _| false, |_, y, _| y < 4);
        assert_eq!(
            skirted(&only_low),
            0,
            "a skirt laid on another row's answer"
        );
    }

    /// All the skirt fixtures above sit at the node's *low* edge (`x == 0`,
    /// `plane == 0`), where `push_skirt`'s `outside()` reports the cell just
    /// past it as `g[d] == -1`. The *high* edge (`plane == edge`, i.e.
    /// `dims[d]`) must report `g[d] == edge` instead -- a property nothing
    /// above exercises, since a `may_be_solid` that is `true` (or `false`)
    /// everywhere cannot tell `-1` from `edge` apart. Here `may_be_solid`
    /// does care which one it was asked about.
    #[test]
    fn a_skirt_at_the_high_edge_asks_may_be_solid_about_the_cell_past_that_edge_not_before_it() {
        let registry = registry();
        // The high-edge mirror of the fixture above: solid at x == SIZE-1,
        // from y >= 8 up.
        let chunk = Chunk::from_fn(|x, y, _| {
            if x == 15 && y >= 8 {
                BlockId::STONE
            } else {
                BlockId::AIR
            }
        });
        let skirted = |m: &Mesh| {
            m.vertices
                .iter()
                .filter(|v| v.face() == Face::PosX && v.y() < 8)
                .count()
        };
        let wanted_past_the_high_edge =
            chunk.build_mesh_with_neighbours(&ctx(&registry), |_, _, _| false, |x, _, _| x == 16);
        assert!(
            skirted(&wanted_past_the_high_edge) > 0,
            "may_be_solid(16, _, _) = true should still get a skirt at the high edge"
        );
        let wanted_only_before_the_low_edge =
            chunk.build_mesh_with_neighbours(&ctx(&registry), |_, _, _| false, |x, _, _| x == -1);
        assert_eq!(
            skirted(&wanted_only_before_the_low_edge),
            0,
            "a high-edge skirt must ask may_be_solid about x == 16, not x == -1"
        );
    }

    /// **Side textures stand upright, unmirrored, on all four sides.** A
    /// texture's row 0 is its top, so on a wall the highest corners take
    /// `v = 0`; and seen from outside, `u` grows to the viewer's right.
    ///
    /// The owner's screenshot: grass sides had their green edge on the left
    /// of X-facing walls and along the bottom of Z-facing ones, because the
    /// texture axes followed the mesher's sweep axes rather than "up".
    #[test]
    fn side_faces_are_textured_upright_and_unmirrored() {
        // 1 wide in x, 3 tall, 2 deep -- merged quads, so tiling is covered too.
        let mut chunk = empty();
        for y in 5..8 {
            for z in 5..7 {
                set(&mut chunk, 5, y, z);
            }
        }
        let registry = registry();
        let mesh = chunk.build_mesh(&ctx(&registry));
        let top = 8u32;

        let mut sides = 0;
        for quad in mesh.vertices.chunks(4) {
            let face = quad[0].face();
            let n = face.normal();
            if n[1] != 0.0 {
                continue;
            }
            sides += 1;
            // Looking at the face from outside: forward is -n, up is +y.
            let right = cross([-n[0], -n[1], -n[2]], [0.0, 1.0, 0.0]);
            for (a, tile) in quad.iter().zip(tiles_from_the_corner(quad)) {
                assert_eq!(
                    tile.1,
                    top - a.y(),
                    "{face:?}: v is not measured down from the top"
                );
                for b in quad {
                    let along = sub(position(*b), position(*a));
                    let dist = along[0] * right[0] + along[2] * right[2];
                    assert_eq!(
                        (b.tile().0 - a.tile().0) as f32,
                        dist,
                        "{face:?}: u does not grow to the viewer's right"
                    );
                }
            }
        }
        assert_eq!(sides, 4, "expected one merged quad per side");
    }

    /// Two columns side by side on a two-by-two lattice: `a` (x = 0) one
    /// block lower than `b` (x = 1) as built, but whose parent stands
    /// higher. As built, `b`'s riser faces `a`; at full morph `a` must face
    /// `b` -- a riser the mesh lays down with no height (issue #380's
    /// study). Both rows of z are alike.
    fn two_columns(a: [i32; 2], b: [i32; 2]) -> (Mesh, MorphColumns) {
        two_columns_under(a, b, true, None)
    }

    /// [`two_columns`], with `a`'s columns morphing or not, under `parent`.
    fn two_columns_under(
        a: [i32; 2],
        b: [i32; 2],
        a_morphs: bool,
        parent: Option<ParentView>,
    ) -> (Mesh, MorphColumns) {
        let registry = registry();
        let entry = |c: [i32; 2]| [c[0], c[1], c[0], c[1]];
        let mut columns = Vec::new();
        for _z in -1..=2 {
            // x = -1 and x = 2 stand as the column beside them.
            columns.extend([entry(a), entry(a), entry(b), entry(b)]);
        }
        let morphs = (0..columns.len()).map(|k| a_morphs || k % 4 >= 2).collect();
        let morph = MorphColumns {
            n: 2,
            level: 1,
            morphs,
            columns,
            parent,
        };
        let top = |x: i32| if x == 0 { a[0] } else { b[0] };
        let mesh = greedy_mesh_morph(
            [2, 8, 2],
            [1, 1, 1],
            |x, y, z| {
                if (0..2).contains(&x) && (0..2).contains(&z) && y >= 0 && y < top(x) {
                    BlockId(1)
                } else {
                    BlockId::AIR
                }
            },
            |_, _, _| false,
            |_, _, _| true,
            |_, _, _| false,
            |_, _, _| Beside::Open,
            &ctx(&registry),
            Some(&morph),
            MeshLight::FULL,
        )
        .opaque;
        (mesh, morph)
    }

    #[test]
    fn a_riser_only_the_morph_opens_is_laid_flat_and_opens_to_the_parent() {
        // a: top face row 2, parent's 4. b: 3, parent's 3.
        let (mesh, _) = two_columns([2, 4], [3, 3]);
        let quads: Vec<&[Vertex]> = mesh.vertices.chunks(4).collect();
        // a's latent riser: facing +x on the plane x = 1, flat at row 2,
        // its top edge to 4 and its foot to 3 (b's target) at full morph.
        let latent: Vec<&&[Vertex]> = quads
            .iter()
            .filter(|q| q[0].face() == Face::PosX && q[0].x() == 1)
            .collect();
        assert_eq!(latent.len(), 2, "one per row of z: {latent:?}");
        for q in latent {
            assert!(q
                .iter()
                .all(|v| v.is_latent() && v.y() == 2 && v.morph_level() == 1));
            let mut deltas: Vec<f32> = q.iter().map(|v| v.morph_delta()).collect();
            deltas.sort_by(|p, q| p.partial_cmp(q).unwrap());
            // Its top edge rises to a's parent's top (4); its foot stays at
            // 2, since b does not move (`riser_map`: a foot never rises
            // beside a still neighbour; the part under b's top is behind b).
            assert_eq!(deltas, vec![0.0, 0.0, 2.0, 2.0]);
        }
        // b's riser as built (row 2..3, facing -x) folds down onto 3: its
        // foot rises one row, its top stays.
        let built: Vec<&&[Vertex]> = quads
            .iter()
            .filter(|q| q[0].face() == Face::NegX && q[0].x() == 1)
            .collect();
        assert!(!built.is_empty());
        for q in built {
            assert!(!q.iter().any(|v| v.is_latent()));
            for v in q.iter() {
                let expected = if v.y() == 2 { 1.0 } else { 0.0 };
                assert_eq!(v.morph_delta(), expected, "{v:?}");
            }
        }
        // a's top moves to its parent's, b's not at all -- and a's, which
        // moves, is one quad per cell (no T-junction on an edge that moves),
        // where b's, which stays, merges over both rows of z as before.
        let tops: Vec<&&[Vertex]> = quads.iter().filter(|q| q[0].face() == Face::PosY).collect();
        let (moving, still): (Vec<&[Vertex]>, Vec<&[Vertex]>) =
            tops.iter().map(|q| **q).partition(|q| q[0].y() == 2);
        assert_eq!(moving.len(), 2, "a's top, one quad per cell: {moving:?}");
        assert_eq!(still.len(), 1, "b's top, merged: {still:?}");
        for q in moving {
            assert!(
                q.iter().all(|v| v.morph_delta() == 2.0 && v.x() <= 1),
                "{q:?}"
            );
            let z: Vec<u32> = q.iter().map(|v| v.z()).collect();
            assert_eq!(
                z.iter().max().unwrap() - z.iter().min().unwrap(),
                1,
                "one cell"
            );
        }
        assert!(still[0].iter().all(|v| v.morph_delta() == 0.0));
    }

    /// The riser rule's own properties, over every small case: it never
    /// inverts (a top at or over its foot, as built and at full morph); its
    /// top is its column's; beside a neighbour that does not move its foot
    /// never rises; and between two columns that do not move it does not
    /// move at all.
    #[test]
    fn a_riser_never_inverts_and_its_foot_never_rises_beside_a_still_neighbour() {
        let r = 0..4;
        for top in r.clone() {
            for target in r.clone() {
                for nb_top in r.clone() {
                    for nb_target in r.clone() {
                        for floor in 0..=nb_top {
                            // A neighbour's floor at full morph is the
                            // lowest of fewer levels than as built (no finer
                            // one), so for one that does not move it is
                            // never under its floor as built.
                            let lowest = if nb_target == nb_top { floor } else { 0 };
                            for tfloor in lowest..=nb_target {
                                let (own, nb) = (
                                    [top, target, top, target],
                                    [nb_top, nb_target, floor, tfloor],
                                );
                                let Some([s0, s1, t0, t1]) = riser_map(own, nb) else {
                                    continue;
                                };
                                assert!(s0 <= s1 && t0 <= t1, "{own:?} {nb:?}");
                                assert_eq!((s1, t1), (top, target));
                                if nb_target == nb_top {
                                    assert!(t0 <= s0, "{own:?} {nb:?}: the foot rises");
                                }
                                if nb_target == nb_top && target == top {
                                    assert_eq!((s0, s1), (t0, t1), "{own:?} {nb:?} moves");
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    /// **A riser's rows move with its top, one for one** (the colour
    /// morph): `a` stands at row 2 and its parent at 5, `b` at 1 and still,
    /// so `a`'s riser toward `b` (row 1) grows from one row to four. Its row
    /// rises whole, three rows, onto the parent riser's top row -- not
    /// stretched over all four -- and a latent riser, flat at row 1, opens
    /// under it to the three rows left at the foot, its texture one tile a
    /// row at full morph.
    #[test]
    fn a_growing_riser_moves_its_rows_whole_and_lays_its_foot() {
        let (mesh, _) = two_columns([2, 5], [1, 1]);
        let quads: Vec<&[Vertex]> = mesh.vertices.chunks(4).collect();
        let riser: Vec<&&[Vertex]> = quads
            .iter()
            .filter(|q| q[0].face() == Face::PosX && q[0].x() == 1)
            .collect();
        let (latent, rows): (Vec<&[Vertex]>, Vec<&[Vertex]>) =
            riser.iter().map(|q| **q).partition(|q| q[0].is_latent());
        assert_eq!(rows.len(), 2, "one per row of z: {rows:?}");
        for q in rows {
            assert!(
                q.iter().all(|v| v.morph_delta() == 3.0),
                "the row moves whole: {q:?}"
            );
        }
        assert_eq!(latent.len(), 2, "a foot per row of z: {latent:?}");
        for q in latent {
            for (v, tile) in q.iter().zip(tiles_from_the_corner(q)) {
                assert_eq!(v.y(), 1, "{v:?}");
                let top = v.morph_delta() == 3.0;
                assert!(top || v.morph_delta() == 0.0, "{v:?}");
                assert_eq!(tile.1, if top { 0 } else { 3 }, "one tile a row: {v:?}");
            }
        }
    }

    /// **A face of a morphing column carries what its parent draws where it
    /// goes** (the colour morph): `a` rises from row 2 to 5 under a parent
    /// top at 5 in layer 9, dark at its corner (0, 0). `a`'s tops carry
    /// layer 9 and the parent's openness at their corners at full morph --
    /// none at (0, 0), half on the parent's diagonal -- while `b`, whose top
    /// the parent draws nothing over, carries none; and with `a` not
    /// morphing (a pit beside it, say) neither does `a`.
    #[test]
    fn a_morphing_columns_faces_carry_what_the_parent_draws() {
        let corners = [
            ([0, 5, 0], 0),
            ([0, 5, 2], 3),
            ([2, 5, 2], 3),
            ([2, 5, 0], 3),
        ];
        let vertices = corners
            .iter()
            .map(|&([x, y, z], ao)| Vertex::new(x, y, z, ao, Face::PosY, 9))
            .collect();
        let parent_mesh = Mesh {
            vertices,
            indices: vec![0, 1, 2, 0, 2, 3],
            face_indices: [0; 6],
            ..Default::default()
        };
        let parent = || {
            ParentView::new(
                std::sync::Arc::new(crate::ParentFaces::from_mesh(&parent_mesh, [1; 3])),
                [0; 3],
            )
        };
        // Top-face corners at rest row `y`: `a`'s at 2, `b`'s at 1.
        let tops = |mesh: &Mesh, y: u32| -> Vec<Vertex> {
            mesh.vertices
                .iter()
                .copied()
                .filter(|v| v.face() == Face::PosY && v.y() == y)
                .collect()
        };
        let (mesh, _) = two_columns_under([2, 5], [1, 1], true, Some(parent()));
        let a = tops(&mesh, 2);
        assert!(!a.is_empty());
        for v in &a {
            let (layer, open) = v.parent().unwrap_or_else(|| panic!("no parent: {v:?}"));
            assert_eq!(layer, 9, "{v:?}");
            if (v.x(), v.z()) == (0, 0) {
                assert_eq!(open, 0.0, "{v:?}");
            }
            if (v.x(), v.z()) == (1, 1) {
                assert!((open - 0.5).abs() < 0.01, "{v:?}");
            }
        }
        let b = tops(&mesh, 1);
        assert!(!b.is_empty() && b.iter().all(|v| v.parent().is_none()));
        // `a`'s riser toward `b` grows from row 1 to rows 1..5, its row
        // rising to 4..5 and a latent foot opening under it to rows 1..4.
        // Under a parent wall there of two quads -- rows 1..2 in layer 11,
        // rows 2..5 in layer 12 -- the foot is laid in two pieces, 1..2 and
        // 2..4 at full morph, each drawn in its parent quad's layer from the
        // start (so it does not cross-fade while it opens), facing +x as a
        // riser does once open.
        let mut wall = Mesh {
            vertices: parent_mesh.vertices.clone(),
            indices: parent_mesh.indices.clone(),
            face_indices: [0; 6],
            ..Default::default()
        };
        for (rows, layer) in [((1, 2), 11), ((2, 5), 12)] {
            let start = wall.vertices.len() as u32;
            let (y0, y1) = rows;
            wall.vertices.extend(
                [[1, y0, 0], [1, y1, 0], [1, y1, 2], [1, y0, 2]]
                    .map(|[x, y, z]| Vertex::new(x, y, z, 3, Face::PosX, layer)),
            );
            wall.indices.extend([0, 1, 2, 0, 2, 3].map(|k| start + k));
        }
        let under_wall = ParentView::new(
            std::sync::Arc::new(crate::ParentFaces::from_mesh(&wall, [1; 3])),
            [0; 3],
        );
        let (mesh, _) = two_columns_under([2, 5], [1, 1], true, Some(under_wall));
        let at_full = |v: &Vertex| [v.x() as f32, v.y() as f32 + v.morph_delta(), v.z() as f32];
        let mut pieces = Vec::new();
        for quad in mesh.indices.chunks(6) {
            let v: Vec<Vertex> = quad.iter().map(|&i| mesh.vertices[i as usize]).collect();
            if !(v[0].face() == Face::PosX && v[0].x() == 1 && v[0].is_latent()) {
                continue;
            }
            // Its first triangle, at full morph, faces +x.
            let [p0, p1, p2] = [0, 1, 2].map(|k| at_full(&v[k]));
            let (e1, e2) = (
                [p1[0] - p0[0], p1[1] - p0[1], p1[2] - p0[2]],
                [p2[0] - p0[0], p2[1] - p0[1], p2[2] - p0[2]],
            );
            assert!(
                e1[1] * e2[2] - e1[2] * e2[1] > 0.0,
                "a foot faces away: {v:?}"
            );
            let ys: Vec<f32> = v.iter().map(|x| at_full(x)[1]).collect();
            let (bot, top) = (
                ys.iter().cloned().fold(f32::MAX, f32::min),
                ys.iter().cloned().fold(f32::MIN, f32::max),
            );
            pieces.push((bot, top, v[0].tex_layer(), v[0].parent().map(|p| p.0)));
        }
        pieces.sort_by(|a, b| a.partial_cmp(b).unwrap());
        pieces.dedup();
        assert_eq!(
            pieces,
            vec![(1.0, 2.0, 11, Some(11)), (2.0, 4.0, 12, Some(12))],
            "the foot's pieces, at full morph"
        );
        let (still, _) = two_columns_under([2, 5], [1, 1], false, Some(parent()));
        let a = tops(&still, 2);
        assert!(!a.is_empty() && a.iter().all(|v| v.parent().is_none()));
    }

    #[test]
    fn no_morph_lays_no_latent_riser_and_moves_nothing() {
        // The same ground with every target its own top: today's mesh.
        let (mesh, _) = two_columns([2, 2], [3, 3]);
        assert!(mesh
            .vertices
            .iter()
            .all(|v| v.morph_delta() == 0.0 && !v.is_latent()));
    }

    #[test]
    fn single_block_makes_six_quads() {
        let mut chunk = empty();
        set(&mut chunk, 5, 5, 5);
        let registry = registry();
        let mesh = chunk.build_mesh(&ctx(&registry));
        assert_eq!(mesh.vertices.len(), 24, "6 quads * 4 vertices");
        assert_eq!(mesh.triangle_count(), 12);
    }

    #[test]
    fn full_chunk_merges_each_face_into_one_quad() {
        let chunk = uniform(BlockId::STONE);
        let registry = registry();
        let mesh = chunk.build_mesh(&ctx(&registry));
        // Only the 6 outer faces are visible, each merged into a single quad.
        assert_eq!(mesh.triangle_count(), 12);
    }

    #[test]
    fn full_chunk_gets_no_skirts_since_every_border_wall_already_reaches_the_floor() {
        // A skirt only adds anything when a border wall's own base sits above
        // the lattice floor (see the doc comment on `push_skirt`) -- a fully
        // solid chunk's four side walls all start at y=0, so this must stay
        // exactly the 6-quad/12-triangle shell above, not 6 quads plus skirts.
        let chunk = uniform(BlockId::STONE);
        let registry = registry();
        let mesh = chunk.build_mesh(&ctx(&registry));
        assert_eq!(mesh.triangle_count(), 12, "no skirt geometry added");
    }

    #[test]
    fn skirt_extends_a_border_wall_down_by_one_cell_above_the_floor() {
        // A synthetic height difference at the node's own x=0 edge: solid
        // only from y=8 up, as if this node's sampled terrain doesn't reach
        // all the way down to the lattice floor there -- exactly the shape a
        // coarser or finer neighbour's differently-sampled edge might not
        // line up with, which a skirt papers over (§6.4).
        let chunk = Chunk::from_fn(|x, y, _| {
            if x == 0 && y >= 8 {
                BlockId::STONE
            } else {
                BlockId::AIR
            }
        });
        let registry = registry();
        let mesh = chunk.build_mesh(&ctx(&registry));

        // The border wall itself (NegX: outward-facing where x=0 is solid and
        // x=-1 is treated as air) spans y in [8, 16). The skirt is the extra
        // one-cell-tall quad directly below it, y in [7, 8).
        let has_skirt = mesh.vertices.as_chunks::<4>().0.iter().any(|quad| {
            quad.iter().all(|v| v.face() == Face::NegX)
                && quad.iter().map(|v| v.y()).min() == Some(7)
                && quad.iter().map(|v| v.y()).max() == Some(8)
        });
        assert!(has_skirt, "expected a one-cell skirt quad at y in [7, 8)");
    }

    /// A registry with two distinct materials, so a stacked pair of blocks
    /// splits the greedy mask instead of merging into one quad -- which is
    /// what real terrain (dirt over stone) does at every node edge.
    fn two_material_registry() -> BlockRegistry {
        let mat = |name: &str, tex: &str| {
            (
                std::path::PathBuf::from("test-fixture.ron"),
                Material {
                    pass: Default::default(),
                    name: name.to_string(),
                    solid: true,
                    faces: Faces::All(tex.to_string()),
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
        };
        BlockRegistry::from_materials(vec![
            mat("cubara:stone", "stone"),
            mat("cubara:dirt", "dirt"),
        ])
        .expect("fixture registry is valid")
    }

    /// **A slit in a crown is shaded and never black**: a wall of leaves in a wood's shade,
    /// under a row that sticks out over it and over one that sticks out below, takes no
    /// corner shade on top of its level. In the open light it keeps it, so does the underside
    /// of the row over it, and so does a wall of rock in the same slit.
    #[test]
    fn a_slit_in_a_crown_is_shaded_once() {
        let plain = two_material_registry();
        let wood = two_material_registry().with_leaf_shades("cubara:dirt");
        let id = |name| plain.id_of(name).expect("a block");
        let (stone, leaf) = (id("cubara:stone"), id("cubara:dirt"));
        let no = |_: i32, _: i32, _: i32| false;
        let beside = |_: i32, _: i32, _: i32| Beside::Open;
        // The corner shades of the faces that way of the slit, whose back wall is of `block`.
        let shades = |block: BlockId, sky: u8, face: Face| {
            let mut chunk = empty();
            for x in 4..8 {
                chunk.set(x, 4, 3, block);
                chunk.set(x, 5, 4, leaf);
                chunk.set(x, 3, 4, leaf);
            }
            let light = MeshLight::Uniform(CellLight {
                sky,
                parent_sky: sky,
                block: 0,
            });
            let mesh = chunk.build_mesh_lit(&ctx(&wood), no, no, no, beside, None, light);
            let at = |v: &Vertex| match face {
                Face::PosZ => v.z() == 4 && (4..=5).contains(&v.y()),
                _ => v.y() == 5 && v.z() >= 4,
            };
            let quads = mesh.opaque.quads();
            let there = quads.filter(|q| q[0].face() == face && q.iter().all(at));
            let shades: std::collections::BTreeSet<u32> =
                there.flat_map(|q| q.iter().map(|v| v.ao())).collect();
            shades.into_iter().collect::<Vec<_>>()
        };
        let under = crate::UNDER_LEAVES;
        assert_eq!(shades(leaf, under, Face::PosZ), [3], "a slit in the shade");
        assert_eq!(
            shades(leaf, crate::MAX_LIGHT, Face::PosZ),
            [1, 3],
            "in the open light"
        );
        assert!(shades(stone, under, Face::PosZ)[0] < 3, "a wall of rock");
        // An underside deep in a corner: walls on three sides of the cell under a leaf.
        let mut chunk = empty();
        chunk.set(5, 5, 4, leaf);
        [(4, 4, 4), (6, 4, 4), (5, 4, 3)]
            .into_iter()
            .for_each(|(x, y, z)| chunk.set(x, y, z, leaf));
        let light = MeshLight::Uniform(CellLight {
            sky: under,
            parent_sky: under,
            block: 0,
        });
        let mesh = chunk.build_mesh_lit(&ctx(&wood), no, no, no, beside, None, light);
        let underside = mesh
            .opaque
            .quads()
            .find(|q| q[0].face() == Face::NegY && q.iter().all(|v| v.y() == 5 && v.x() >= 5));
        let underside = underside.expect("the underside of the leaf");
        assert!(
            underside.iter().all(|v| v.ao() == 1),
            "an underside keeps it"
        );
    }

    /// **A leaf of a wood has one shade a face** and one of its two lights: a row of leaves
    /// beside a wall is one face, which is three where the corners of each block are shaded
    /// by themselves; in the shade a leaf lets light through and the wall does not. A lamp's
    /// light falls over leaves as over anything, without a step from one to the next.
    #[test]
    fn a_leaf_has_one_shade_a_face() {
        let plain = two_material_registry();
        let wood = two_material_registry().with_leaf_shades("cubara:dirt");
        let id = |name| plain.id_of(name).expect("a block");
        let (stone, leaf) = (id("cubara:stone"), id("cubara:dirt"));
        // Four leaves in a row, and stone over the first of those behind them.
        let mut chunk = empty();
        (4..8).for_each(|x| chunk.set(x, 4, 4, leaf));
        chunk.set(4, 5, 3, stone);
        let shade_of_a_roof = CellLight {
            sky: crate::UNDER_LEAVES,
            parent_sky: crate::UNDER_LEAVES,
            block: 0,
        };
        let no = |_: i32, _: i32, _: i32| false;
        let beside = |_: i32, _: i32, _: i32| Beside::Open;
        // Of each top face at the row `y`: how open its corners are, and their light.
        let tops = |registry: &BlockRegistry, y: u32| {
            let light = MeshLight::Uniform(shade_of_a_roof);
            let mesh = chunk.build_mesh_lit(&ctx(registry), no, no, no, beside, None, light);
            let tops = mesh
                .opaque
                .quads()
                .filter(|quad| quad[0].face() == Face::PosY && quad[0].y() == y);
            tops.map(|quad| quad.iter().map(|v| (v.ao(), v.sky())).collect::<Vec<_>>())
                .collect::<Vec<_>>()
        };
        let flat = |quad: &Vec<(u32, u32)>| quad.iter().all(|corner| *corner == quad[0]);
        let (by_corner, by_face) = (tops(&plain, 5), tops(&wood, 5));
        assert!(!by_corner.iter().all(flat) && by_face.iter().all(flat));
        assert_eq!((by_corner.len(), by_face.len()), (3, 1));
        let shade = u32::from(crate::UNDER_LEAVES);
        assert_eq!(by_corner[0][0].1, shade);
        assert_eq!(by_face[0][0].1, u32::from(leaf_light(crate::UNDER_LEAVES)));
        assert_eq!(tops(&wood, 6)[0][0].1, shade, "the stone");

        // A lamp to the left: its light falls off along the row, and where two leaves
        // meet they have the same of it.
        let cell = |x: i32, _: i32, _: i32| {
            Some(CellLight {
                block: (12 - x) as u8,
                ..shade_of_a_roof
            })
        };
        let light = MeshLight::Cells {
            cell: &cell,
            covered: &|_, _, _| CellLight::DARK,
        };
        let mesh = chunk.build_mesh_lit(&ctx(&wood), no, no, no, beside, None, light);
        let tops = mesh.opaque.quads();
        let tops = tops.filter(|quad| quad[0].face() == Face::PosY && quad[0].y() == 5);
        let corners = tops.flatten().map(|v| (v.x(), v.block_light()));
        let lit: std::collections::BTreeSet<(u32, u32)> = corners.collect();
        assert_eq!(lit.len(), 5, "one light a corner: {lit:?}");
    }

    fn layer_per_texture(name: &str) -> u32 {
        match name {
            "stone" => 0,
            "dirt" => 1,
            other => panic!("unexpected texture {other}"),
        }
    }

    /// Every (face, cell) a quad covers, with the texture layer that covers
    /// it. Two entries under one key means two coplanar, same-facing quads
    /// overlap -- which is exactly what z-fights on the GPU.
    fn coverage(mesh: &Mesh) -> std::collections::HashMap<(Face, u32, u32, u32), Vec<u32>> {
        let mut covered: std::collections::HashMap<(Face, u32, u32, u32), Vec<u32>> =
            std::collections::HashMap::new();
        for quad in mesh.vertices.as_chunks::<4>().0 {
            let face = quad[0].face();
            let layer = quad[0].tex_layer();
            let (xs, ys, zs) = (
                quad.iter().map(|v| v.x()),
                quad.iter().map(|v| v.y()),
                quad.iter().map(|v| v.z()),
            );
            let (x0, x1) = (xs.clone().min().unwrap(), xs.max().unwrap());
            let (y0, y1) = (ys.clone().min().unwrap(), ys.max().unwrap());
            let (z0, z1) = (zs.clone().min().unwrap(), zs.max().unwrap());
            // A quad is flat in one axis; the cells it covers span the other
            // two. `max` is the far corner, so the cell range is `min..max`.
            for x in x0..x1.max(x0 + 1) {
                for y in y0..y1.max(y0 + 1) {
                    for z in z0..z1.max(z0 + 1) {
                        covered.entry((face, x, y, z)).or_default().push(layer);
                    }
                }
            }
        }
        covered
    }

    #[test]
    fn a_skirt_never_covers_a_cell_that_already_has_its_own_face() {
        // Real terrain at a node edge is not solid-over-air; it is one
        // material stacked on another, and *both* are exposed, because a
        // node's own border plane treats the outside as air and so emits a
        // face for every solid cell on it.
        //
        // The greedy mask splits at the material change, so the upper quad's
        // base sits above the lattice floor -- which is precisely the
        // condition `push_skirt` reads as "this wall needs a skirt". It then
        // extends the upper material one cell down, over a cell the lower
        // material already covers with a real face of its own. Two coplanar,
        // same-facing quads with different textures is a z-fight, and it is
        // what shows up in-game as dirt and stone flickering through each
        // other along a node boundary.
        let chunk = Chunk::from_fn(|x, y, _| {
            if x != 0 {
                BlockId::AIR
            } else if y >= 8 {
                BlockId(2) // dirt
            } else {
                BlockId(1) // stone
            }
        });
        let registry = two_material_registry();
        let ctx = MeshContext {
            registry: &registry,
            layer_of: &layer_per_texture,
        };
        let mesh = chunk.build_mesh(&ctx);

        let overlaps: Vec<_> = coverage(&mesh)
            .into_iter()
            .filter(|(_, layers)| layers.len() > 1)
            .collect();
        assert!(
            overlaps.is_empty(),
            "{} cells are covered by more than one coplanar quad, e.g. {:?}",
            overlaps.len(),
            overlaps.first().unwrap()
        );
    }

    #[test]
    fn no_skirt_on_an_interior_wall_away_from_the_node_edge() {
        // A block in the middle of the chunk has no face anywhere near a
        // node-boundary plane (x/z = 0 or SIZE), so none of its faces
        // qualify as a border wall -- the same fixture
        // `single_block_makes_six_quads` uses, re-asserted here to make the
        // "no skirts on interior geometry" property explicit rather than
        // just inherited from an unrelated test staying green.
        let mut chunk = empty();
        set(&mut chunk, 5, 5, 5);
        let registry = registry();
        let mesh = chunk.build_mesh(&ctx(&registry));
        assert_eq!(mesh.triangle_count(), 12, "6 faces, no skirts");
    }

    /// Issue #423: a coarse top's shade is as wide as the riser beside it is
    /// tall (a riser of `k` blocks stands for `k` level-0 steps, each shading
    /// the column at its foot), capped at the cell's width and rounded to the
    /// nearer power of two, a tie down. A slab of cells with one column
    /// standing `k` rows above it: the slab tops' corners that the column
    /// occludes carry `log2(width / band)`, the open ones `log2(width)` as
    /// before. For cells of 4 blocks, of 2 (level 1) and of 8 with rows of 4
    /// (level 3) -- and for the slab's underside with the column hanging
    /// from it, where the corners are wound the other way.
    #[test]
    fn a_coarse_top_is_shaded_as_wide_as_the_riser_is_tall() {
        let registry = registry();
        let c = ctx(&registry);
        // The cell, then: k rows -> log2(cell width / the shade band).
        type Risers = &'static [(i32, u32)];
        let cases: [([i32; 3], Risers); 3] = [
            // bands of 1, 2, 2 (3 is a tie between 2 and 4: down), 4, 4.
            ([4, 1, 4], &[(1, 2), (2, 1), (3, 1), (4, 0), (6, 0)]),
            // bands of 1, 2, 2: the cap is the cell's own width.
            ([2, 1, 2], &[(1, 1), (2, 0), (3, 0)]),
            // rows of four blocks: bands of 4, 8, 8.
            ([8, 4, 8], &[(1, 1), (2, 0), (3, 0)]),
        ];
        for (scale, risers) in cases {
            let full = (scale[0] as u32).trailing_zeros();
            for &(k, expected) in risers {
                for ceiling in [false, true] {
                    // Twelve rows: the slab is the bottom one, or the top one
                    // with the column hanging under it.
                    let (slab, column) = if ceiling {
                        (11, 11 - k..=10)
                    } else {
                        (0, 1..=k)
                    };
                    let mesh = greedy_mesh(
                        [4, 12, 4],
                        scale,
                        |x, y, z| {
                            let solid = (0..4).contains(&x)
                                && (0..4).contains(&z)
                                && (y == slab || ((x, z) == (2, 2) && column.contains(&y)));
                            if solid {
                                BlockId::STONE
                            } else {
                                BlockId::AIR
                            }
                        },
                        |_, _, _| false,
                        |_, _, _| false,
                        &c,
                    );
                    // The slab's faces toward the column: its tops, or its
                    // underside.
                    let (face, plane) = if ceiling {
                        (Face::NegY, 11 * scale[1])
                    } else {
                        (Face::PosY, scale[1])
                    };
                    let at = format!("cells {scale:?}, a riser of {k} rows, ceiling {ceiling}");
                    let (mut shaded, mut open) = (0, 0);
                    for v in &mesh.vertices {
                        if v.face() != face || v.y() != plane as u32 {
                            continue;
                        }
                        if v.ao() < 3 {
                            shaded += 1;
                            assert_eq!(v.ao_width_log2(), expected, "{at}");
                        } else {
                            open += 1;
                            assert_eq!(v.ao_width_log2(), full, "{at}: an open corner");
                        }
                    }
                    assert!(
                        shaded >= 8 && open >= 8,
                        "{at}: {shaded} shaded, {open} open"
                    );
                    // Walls carry no width.
                    for v in &mesh.vertices {
                        if v.face() != Face::PosY && v.face() != Face::NegY {
                            assert_eq!(v.ao_width_log2(), 0, "{at}: {:?}", v.face());
                        }
                    }
                }
            }
        }
    }

    /// Issue #423: the riser that sets a corner's shade band is the one
    /// *beside* the top's edge; a taller diagonal neighbour adds to the
    /// corner's occlusion and does not widen the band, and sets it only
    /// where it occludes alone. A slab of 4-block cells with a column of 2
    /// rows at cell (2, 1) and one of 4 rows at cell (2, 2):
    ///
    /// - cell (1, 1)'s corner toward them has the 2-row column beside it and
    ///   the 4-row one diagonal: band 2, `log2(4 / 2) = 1` (the taller of
    ///   the three would say band 4, 0);
    /// - cell (1, 3)'s corner toward the 4-row column has it diagonal and
    ///   nothing beside: band 4, 0.
    #[test]
    fn a_coarse_tops_shade_band_is_set_by_the_riser_beside_it() {
        let registry = registry();
        let c = ctx(&registry);
        let mesh = greedy_mesh(
            [4, 12, 4],
            [4, 1, 4],
            |x, y, z| {
                let solid = (0..4).contains(&x)
                    && (0..4).contains(&z)
                    && (y == 0
                        || ((x, z) == (2, 1) && (1..=2).contains(&y))
                        || ((x, z) == (2, 2) && (1..=4).contains(&y)));
                if solid {
                    BlockId::STONE
                } else {
                    BlockId::AIR
                }
            },
            |_, _, _| false,
            |_, _, _| false,
            &c,
        );
        // The corner at block (x, z) of the slab-top quad whose opposite
        // corner is at (ox, oz).
        let corner = |x: u32, z: u32, ox: u32, oz: u32| -> Vertex {
            let quads: Vec<&[Vertex; 4]> = mesh
                .vertices
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|q| q[0].face() == Face::PosY && q[0].y() == 1)
                .filter(|q| {
                    let has = |x: u32, z: u32| q.iter().any(|v| (v.x(), v.z()) == (x, z));
                    has(x, z) && has(ox, oz)
                })
                .collect();
            assert_eq!(
                quads.len(),
                1,
                "one slab-top quad from ({ox}, {oz}) to ({x}, {z})"
            );
            *quads[0]
                .iter()
                .find(|v| (v.x(), v.z()) == (x, z))
                .expect("the corner")
        };
        // Cell (1, 1) is blocks 4..8 x 4..8; its corner at (8, 8).
        let beside = corner(8, 8, 4, 4);
        assert!(beside.ao() < 3, "occluded");
        assert_eq!(beside.ao_width_log2(), 1, "the 2-row column beside it");
        // Cell (1, 3) is blocks 4..8 x 12..16; its corner at (8, 12).
        let diagonal = corner(8, 12, 4, 16);
        assert_eq!(diagonal.ao(), 2, "one diagonal occluder");
        assert_eq!(diagonal.ao_width_log2(), 0, "the 4-row column, alone");
    }

    /// Issue #430 (it was issue #423's "only if it is at least half as tall as
    /// the riser that sets the band"): an occluder of any height darkens a
    /// coarse top's corner, over the band. A slab of 8-block cells; beside cell
    /// (1, 1) a column 8 rows tall on one side and a `short` one on the other.
    /// At the corner between them the tall one sets the band (the whole cell)
    /// and the short one counts too, however short: two occluders, the corner
    /// fully shaded. At the short column's own far corner its shade is its
    /// own band's, whatever it is beside.
    #[test]
    fn an_occluder_of_any_height_darkens_the_corner() {
        let registry = registry();
        let c = ctx(&registry);
        // Rows of the short column; AO at the corner between the two; log2
        // of (cell width / the short column's own band).
        for (short, between, own_width) in [(2, 0u32, 2u32), (3, 0, 2), (4, 0, 1), (8, 0, 0)] {
            let mesh = greedy_mesh(
                [4, 12, 4],
                [8, 1, 8],
                |x, y, z| {
                    let solid = (0..4).contains(&x)
                        && (0..4).contains(&z)
                        && (y == 0
                            || ((x, z) == (2, 1) && (1..=8).contains(&y))
                            || ((x, z) == (1, 2) && (1..=short).contains(&y)));
                    if solid {
                        BlockId::STONE
                    } else {
                        BlockId::AIR
                    }
                },
                |_, _, _| false,
                |_, _, _| false,
                &c,
            );
            // Cell (1, 1) is blocks 8..16 x 8..16; its top is one quad.
            let quads: Vec<&[Vertex; 4]> = mesh
                .vertices
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|q| q[0].face() == Face::PosY && q[0].y() == 1)
                .filter(|q| {
                    let has = |x: u32, z: u32| q.iter().any(|v| (v.x(), v.z()) == (x, z));
                    has(8, 8) && has(16, 16)
                })
                .collect();
            assert_eq!(quads.len(), 1, "a short column of {short} rows");
            let corner = |x: u32, z: u32| -> Vertex {
                *quads[0]
                    .iter()
                    .find(|v| (v.x(), v.z()) == (x, z))
                    .expect("the corner")
            };
            let at = format!("a column of 8 rows and one of {short}");
            let both = corner(16, 16);
            assert_eq!(both.ao(), between, "{at}: the corner between them");
            assert_eq!(both.ao_width_log2(), 0, "{at}: the tall one's band");
            let tall = corner(16, 8);
            assert_eq!(
                (tall.ao(), tall.ao_width_log2()),
                (2, 0),
                "{at}: the tall one alone"
            );
            let low = corner(8, 16);
            assert_eq!(
                (low.ao(), low.ao_width_log2()),
                (2, own_width),
                "{at}: the short one alone"
            );
        }
    }

    /// Issue #423: a coarse riser's foot shade is carried up the wall, as
    /// many rows as the riser is tall and no further than the cell is wide,
    /// no darker than one occluder. A column `k` rows tall on a slab: each
    /// of its four walls is one band from its foot up to the cell's width
    /// (level 2 at its lower edge, open at its upper), and what is left
    /// above it, unshaded. A column one row tall is a foot and nothing else:
    /// shaded by the tread and the tread beside it (level 1), as at level 0.
    ///
    /// Level 0's cells (one block wide) keep the foot row alone; rows of
    /// four under cells of eight make a band of two rows (eight blocks); and
    /// a column hanging from a ceiling, or floating above the slab, has no
    /// foot, so nothing is carried.
    #[test]
    fn a_coarse_risers_foot_shade_is_carried_up_the_wall() {
        assert_eq!(WALL_BAND_SHADE, vertex_ao(true, false, true));
        let registry = registry();
        let c = ctx(&registry);
        // (bottom, top, AO at the lower corners, AO at the upper corners),
        // in rows of the lattice, bottom up.
        type Bands = &'static [(i32, i32, u8, u8)];
        const STANDING: u8 = 0;
        const HANGING: u8 = 1;
        const FLOATING: u8 = 2;
        let cases: [([i32; 3], i32, u8, Bands); 10] = [
            ([4, 1, 4], 1, STANDING, &[(1, 2, 1, 3)]),
            ([4, 1, 4], 2, STANDING, &[(1, 3, 1, 3)]),
            ([4, 1, 4], 3, STANDING, &[(1, 4, 1, 3)]),
            ([4, 1, 4], 4, STANDING, &[(1, 5, 1, 3)]),
            // Taller than the cell is wide: four rows of band, then none.
            ([4, 1, 4], 6, STANDING, &[(1, 5, 1, 3), (5, 7, 3, 3)]),
            // A cell two blocks wide: a band of two rows.
            ([2, 1, 2], 4, STANDING, &[(1, 3, 1, 3), (3, 5, 3, 3)]),
            // Level 0: the foot row and nothing else.
            ([1, 1, 1], 3, STANDING, &[(1, 2, 1, 3), (2, 4, 3, 3)]),
            // Rows of four under a cell of eight: two rows are eight blocks.
            ([8, 4, 8], 3, STANDING, &[(1, 3, 1, 3), (3, 4, 3, 3)]),
            // Hanging from a ceiling: shaded where it meets it, as any wall.
            ([4, 1, 4], 3, HANGING, &[(8, 10, 3, 3), (10, 11, 3, 1)]),
            // Floating two rows above the slab: the slab is no tread of
            // this wall, and nothing is carried up across the gap.
            ([4, 1, 4], 2, FLOATING, &[(3, 5, 3, 3)]),
        ];
        for (scale, k, how, expected) in cases {
            let (slab, column) = match how {
                HANGING => (11, 11 - k..=10),
                FLOATING => (0, 3..=k + 2),
                _ => (0, 1..=k),
            };
            let mesh = greedy_mesh(
                [4, 12, 4],
                scale,
                |x, y, z| {
                    let solid = (0..4).contains(&x)
                        && (0..4).contains(&z)
                        && (y == slab || ((x, z) == (2, 2) && column.contains(&y)));
                    if solid {
                        BlockId::STONE
                    } else {
                        BlockId::AIR
                    }
                },
                |_, _, _| false,
                |_, _, _| false,
                &c,
            );
            let at =
                format!("cells {scale:?}, a column of {k} rows, standing/hanging/floating {how}");
            let (w, v) = (scale[0] as u32, scale[1]);
            let mut walls = 0;
            for face in [Face::PosX, Face::NegX, Face::PosZ, Face::NegZ] {
                // The column's wall that way: inside its own footprint, not
                // the slab's rim.
                let mut bands: Vec<(i32, i32, u8, u8)> = mesh
                    .vertices
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .filter(|q| q[0].face() == face)
                    .filter(|q| {
                        q.iter().all(|p| {
                            (2 * w..=3 * w).contains(&p.x()) && (2 * w..=3 * w).contains(&p.z())
                        })
                    })
                    .map(|q| {
                        let low = q.iter().map(|p| p.y()).min().unwrap();
                        let high = q.iter().map(|p| p.y()).max().unwrap();
                        let ao = |y: u32| -> u8 {
                            let at_y: Vec<u8> = q
                                .iter()
                                .filter(|p| p.y() == y)
                                .map(|p| p.ao() as u8)
                                .collect();
                            assert_eq!(at_y.len(), 2, "{at}: {face:?}");
                            assert_eq!(at_y[0], at_y[1], "{at}: {face:?}, corners at {y}");
                            at_y[0]
                        };
                        (low as i32 / v, high as i32 / v, ao(low), ao(high))
                    })
                    .collect();
                bands.sort();
                assert_eq!(bands, expected, "{at}: {face:?}");
                walls += 1;
            }
            assert_eq!(walls, 4);
        }
    }

    /// Issue #423 (`docs/PROPOSAL_LOD_TRANSITIONS.md` R4): a face of a cell
    /// wider than a block shows one tile per *block*, as level 0 does, not
    /// one tile stretched over the cell. One cell of 4 x 2 x 4 blocks: its
    /// top spans 4 x 4 tiles and each wall 4 across by 2 down.
    #[test]
    fn a_coarse_face_tiles_once_per_block() {
        let registry = registry();
        let c = ctx(&registry);
        let mesh = greedy_mesh(
            [3, 3, 3],
            [4, 2, 4],
            |x, y, z| {
                if (x, y, z) == (1, 1, 1) {
                    BlockId::STONE
                } else {
                    BlockId::AIR
                }
            },
            |_, _, _| false,
            |_, _, _| false,
            &c,
        );
        assert_eq!(mesh.triangle_count(), 12);
        for quad in mesh.vertices.as_chunks::<4>().0 {
            let span = |f: fn(&Vertex) -> i32| {
                quad.iter().map(f).max().unwrap() - quad.iter().map(f).min().unwrap()
            };
            let (u, v) = (span(|v| v.tile().0), span(|v| v.tile().1));
            match quad[0].face() {
                Face::PosY | Face::NegY => assert_eq!((u, v), (4, 4), "top or bottom"),
                face => assert_eq!((u, v), (4, 2), "{face:?}: across by down"),
            }
        }
    }

    #[test]
    fn vertex_ao_levels() {
        assert_eq!(
            vertex_ao(false, false, false),
            3,
            "no occluders → brightest"
        );
        assert_eq!(
            vertex_ao(true, false, false),
            2,
            "one side occludes one step"
        );
        assert_eq!(
            vertex_ao(false, true, true),
            1,
            "side + corner occlude two steps"
        );
        assert_eq!(
            vertex_ao(true, true, false),
            0,
            "two solid sides fully occlude"
        );
    }

    /// The shades that are read by the row are the rule's, whatever stands round a face.
    #[test]
    fn the_shades_by_the_row_are_the_rules() {
        let at = |bit: usize| {
            [
                (-1, -1),
                (0, -1),
                (1, -1),
                (-1, 0),
                (1, 0),
                (-1, 1),
                (0, 1),
                (1, 1),
            ][bit]
        };
        let registry = registry();
        for (round, shades) in SHADES.iter().enumerate() {
            for d in 0..3 {
                let (u, v) = across(d);
                let mut chunk = empty();
                for (du, dv) in (0..8).filter(|bit| round >> bit & 1 == 1).map(at) {
                    let mut p = [0; 3];
                    (p[d], p[u], p[v]) = (5, 7 + du, 9 + dv);
                    let [x, y, z] = p.map(|c: i32| c as usize);
                    set(&mut chunk, x, y, z);
                }
                let block = |x: i32, y: i32, z: i32| chunk.get(x as usize, y as usize, z as usize);
                let solid = |x: i32, y: i32, z: i32| block(x, y, z) != BlockId::AIR;
                let cells = Cells::read([16; 3], &registry, block);
                let read = cells.round(d, 5, (7, 9)).expect("inside");
                assert_eq!(usize::from(read), round, "across {d}");
                let rule = face_ao_of(&solid, d, u, v, 5, 7, 9);
                assert_eq!(*shades, rule, "{round:08b} across {d}");
            }
        }
    }

    /// **A face's shade is the corner rule of the cells round it**, whichever of the eight
    /// are solid, along each axis; and no cell is asked for twice.
    #[test]
    fn a_faces_shade_asks_each_cell_round_it_once() {
        const ROUND: [[i32; 2]; 8] = [
            [-1, -1],
            [0, -1],
            [1, -1],
            [-1, 0],
            [1, 0],
            [-1, 1],
            [0, 1],
            [1, 1],
        ];
        for (d, held) in (0..3).flat_map(|d| (0..256u32).map(move |held| (d, held))) {
            let (u, v) = ((d + 1) % 3, (d + 2) % 3);
            let is = |du: i32, dv: i32| {
                let k = ROUND.iter().position(|&c| c == [du, dv]);
                held >> k.expect("a cell round the face") & 1 == 1
            };
            let asked = std::cell::RefCell::new(Vec::new());
            let solid = |x: i32, y: i32, z: i32| {
                let p = [x, y, z];
                assert_eq!(p[d], 7, "not before the face");
                assert!(!asked.borrow().contains(&p), "{p:?} asked for twice");
                asked.borrow_mut().push(p);
                is(p[u] - 4, p[v] - 9)
            };
            let want = [[-1, -1], [1, -1], [1, 1], [-1, 1]]
                .map(|[su, sv]| vertex_ao(is(su, 0), is(0, sv), is(su, sv)));
            assert_eq!(face_ao_of(&solid, d, u, v, 7, 4, 9), want, "{held:08b}");
        }
    }

    #[test]
    fn lone_block_is_fully_lit() {
        let mut chunk = empty();
        set(&mut chunk, 5, 5, 5);
        let registry = registry();
        let mesh = chunk.build_mesh(&ctx(&registry));
        assert!(
            mesh.vertices.iter().all(|v| v.ao() == 3),
            "a block with no neighbours has no occluded corners"
        );
    }

    #[test]
    fn neighbour_darkens_a_corner() {
        // Two diagonally-touching blocks: each occludes a corner of the other's faces.
        let mut chunk = empty();
        set(&mut chunk, 5, 5, 5);
        set(&mut chunk, 6, 6, 5);
        let registry = registry();
        let mesh = chunk.build_mesh(&ctx(&registry));
        assert!(
            mesh.vertices.iter().any(|v| v.ao() < 3),
            "a diagonal neighbour should occlude at least one corner"
        );
    }

    /// World-space bounds over a mesh's vertices.
    fn bounds(mesh: &Mesh) -> ([f32; 3], [f32; 3]) {
        let mut min = [f32::MAX; 3];
        let mut max = [f32::MIN; 3];
        for &v in &mesh.vertices {
            let p = position(v);
            for a in 0..3 {
                min[a] = min[a].min(p[a]);
                max[a] = max[a].max(p[a]);
            }
        }
        (min, max)
    }

    #[test]
    fn lod_keeps_footprint_and_merges_full_chunk() {
        // A full chunk downsamples to a full coarse chunk: still six merged faces,
        // and it must occupy the same 0..16 world footprint (scale compensates).
        let chunk = uniform(BlockId::STONE);
        let registry = registry();
        let ctx = ctx(&registry);
        for level in 1..=4 {
            let mesh = chunk.build_mesh_lod(&ctx, level);
            assert_eq!(
                mesh.triangle_count(),
                12,
                "level {level}: one quad per face"
            );
            assert_eq!(
                bounds(&mesh),
                ([0.0; 3], [16.0; 3]),
                "level {level} footprint"
            );
        }
    }

    #[test]
    fn lod_downsamples_a_slab_cleanly() {
        // Bottom half solid (fine y < 8) → at LOD 1 the coarse cells for y 0..4 are
        // fully solid and 4..8 empty, so it's a clean slab whose top sits at world y=8.
        let chunk = Chunk::from_fn(|_, y, _| if y < 8 { BlockId::STONE } else { BlockId::AIR });
        let registry = registry();
        let mesh = chunk.build_mesh_lod(&ctx(&registry), 1);
        assert_eq!(mesh.triangle_count(), 12, "slab = six merged faces");
        let (min, max) = bounds(&mesh);
        assert_eq!((min[1], max[1]), (0.0, 8.0), "slab spans world y 0..8");
    }

    #[test]
    fn lod_reduces_triangles_on_stepped_terrain() {
        // A diagonal staircase has many stair-step faces at full res; downsampling
        // merges the steps into coarser ones, so LOD 1 has strictly fewer triangles.
        let chunk = Chunk::from_fn(|x, y, _| {
            if (y as i32) <= x as i32 {
                BlockId::STONE
            } else {
                BlockId::AIR
            }
        });
        let registry = registry();
        let ctx = ctx(&registry);
        let full = chunk.build_mesh(&ctx).triangle_count();
        let lod1 = chunk.build_mesh_lod(&ctx, 1).triangle_count();
        assert!(
            lod1 < full,
            "LOD 1 ({lod1}) should have fewer tris than LOD 0 ({full})"
        );
    }

    #[test]
    fn lod_level_is_capped_not_panicking() {
        // An absurd level clamps to log2(SIZE) rather than producing an empty grid.
        let chunk = uniform(BlockId::STONE);
        let registry = registry();
        assert_eq!(
            chunk.build_mesh_lod(&ctx(&registry), 99).triangle_count(),
            12
        );
    }

    #[test]
    fn quads_are_wound_outward() {
        // Back-face culling relies on every quad being wound CCW/outward, i.e. the
        // geometric normal must agree with the stored (looked-up) normal.
        let mut chunk = empty();
        set(&mut chunk, 5, 5, 5);
        let registry = registry();
        let mesh = chunk.build_mesh(&ctx(&registry));
        for quad in 0..mesh.vertices.len() / 4 {
            let v0 = position(mesh.vertices[quad * 4]);
            let v1 = position(mesh.vertices[quad * 4 + 1]);
            let v2 = position(mesh.vertices[quad * 4 + 2]);
            let geo = cross(sub(v1, v0), sub(v2, v0));
            let n = mesh.vertices[quad * 4].face().normal();
            let dot = geo[0] * n[0] + geo[1] * n[1] + geo[2] * n[2];
            assert!(dot > 0.0, "quad {quad} is wound inward (geo·n = {dot})");
        }
    }

    #[test]
    fn distinct_blocks_never_share_a_merged_quad() {
        // Two adjacent solid materials must not be merged into one quad, even
        // though neither emits a face at their shared boundary (both solid) --
        // otherwise a stone/soil border would render as a single quad wearing
        // one texture. A dedicated registry with two distinct solid materials,
        // since the shared `registry()` fixture only has one.
        let two_materials = BlockRegistry::from_materials(vec![
            (
                std::path::PathBuf::from("a.ron"),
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
            ),
            (
                std::path::PathBuf::from("b.ron"),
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
            ),
        ])
        .unwrap();
        let stone = two_materials.id_of("cubara:stone").unwrap();
        let soil = two_materials.id_of("cubara:soil").unwrap();

        // A slab of stone next to a slab of soil, sharing an internal x=8
        // boundary; both solid, so that boundary emits no face, but the two
        // slabs' *outer* faces must stay as separate quads (different layers).
        let chunk = Chunk::from_fn(|x, _, _| if x < 8 { stone } else { soil });
        let layer_of = |name: &str| if name == "stone" { 0 } else { 1 };
        let mesh_ctx = MeshContext {
            registry: &two_materials,
            layer_of: &layer_of,
        };
        let mesh = chunk.build_mesh(&mesh_ctx);

        let layers: std::collections::HashSet<u32> =
            mesh.vertices.iter().map(|v| v.tex_layer()).collect();
        assert_eq!(
            layers,
            std::collections::HashSet::from([0, 1]),
            "both materials' textures must appear, not just one"
        );
    }

    #[test]
    fn sided_material_gives_each_face_its_own_layer() {
        // Block 1.4b: the mesher, not the shader, resolves face direction to
        // a texture layer -- a single isolated `Sided` block must come out of
        // meshing with its top/bottom/side quads wearing three different
        // layers, driven entirely by `registry.texture_for_face`.
        let registry = BlockRegistry::from_materials(vec![(
            std::path::PathBuf::from("grass.ron"),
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
        )])
        .unwrap();
        let grass = registry.id_of("cubara:grass").unwrap();

        // A single interior block: all 6 faces visible, none merged.
        let chunk = Chunk::from_fn(|x, y, z| {
            if (x, y, z) == (5, 5, 5) {
                grass
            } else {
                BlockId::AIR
            }
        });
        let layer_of = |name: &str| match name {
            "grass_top" => 10,
            "grass_side" => 20,
            "soil" => 30,
            other => panic!("unexpected texture name {other}"),
        };
        let mesh_ctx = MeshContext {
            registry: &registry,
            layer_of: &layer_of,
        };
        let mesh = chunk.build_mesh(&mesh_ctx);

        let layer_by_face: std::collections::HashMap<Face, u32> = mesh
            .vertices
            .iter()
            .map(|v| (v.face(), v.tex_layer()))
            .collect();
        assert_eq!(layer_by_face.get(&Face::PosY), Some(&10), "top");
        assert_eq!(layer_by_face.get(&Face::NegY), Some(&30), "bottom");
        for face in [Face::PosX, Face::NegX, Face::PosZ, Face::NegZ] {
            assert_eq!(layer_by_face.get(&face), Some(&20), "side face {face:?}");
        }
    }

    #[test]
    fn from_fn_of_a_constant_id_stays_uniform() {
        // The real-world path (`World::chunk_at` builds every chunk through
        // `from_fn`) must hit the no-allocation fast path for the common case --
        // an entirely-air or entirely-solid chunk -- not just when constructed
        // directly as `ChunkStorage::Uniform`.
        let chunk = Chunk::from_fn(|_, _, _| BlockId::AIR);
        assert!(matches!(chunk.storage, ChunkStorage::Uniform(BlockId::AIR)));

        let chunk = Chunk::from_fn(|_, _, _| BlockId::STONE);
        assert!(matches!(
            chunk.storage,
            ChunkStorage::Uniform(BlockId::STONE)
        ));
    }

    #[test]
    fn from_fn_of_varying_ids_promotes_and_round_trips() {
        let chunk = Chunk::from_fn(|x, y, z| {
            if x == 3 && y == 4 && z == 5 {
                BlockId::STONE
            } else {
                BlockId::AIR
            }
        });
        assert!(matches!(chunk.storage, ChunkStorage::Palette { .. }));
        assert_eq!(chunk.get(3, 4, 5), BlockId::STONE);
        assert_eq!(chunk.get(0, 0, 0), BlockId::AIR);
        let registry = registry();
        assert!(chunk.is_solid(&registry, 3, 4, 5));
        assert!(!chunk.is_solid(&registry, 0, 0, 0));
    }

    #[test]
    fn chunk_payload_round_trips_uniform_and_palette() {
        let uniform = Chunk::from_fn(|_, _, _| BlockId::STONE);
        let bytes = uniform.write_payload().unwrap();
        let back = Chunk::read_payload(&bytes).unwrap();
        for x in 0..Chunk::SIZE {
            for y in 0..Chunk::SIZE {
                for z in 0..Chunk::SIZE {
                    assert_eq!(back.get(x, y, z), uniform.get(x, y, z));
                }
            }
        }

        let palette = Chunk::from_fn(|x, y, z| BlockId(((x + y * 2 + z * 3) % 5) as u16 + 1));
        let bytes = palette.write_payload().unwrap();
        let back = Chunk::read_payload(&bytes).unwrap();
        for x in 0..Chunk::SIZE {
            for y in 0..Chunk::SIZE {
                for z in 0..Chunk::SIZE {
                    assert_eq!(back.get(x, y, z), palette.get(x, y, z), "x={x} y={y} z={z}");
                }
            }
        }
    }

    #[test]
    fn remap_ids_translates_every_id_without_touching_indices() {
        let chunk = Chunk::from_fn(|x, y, z| BlockId(((x + y + z) % 3) as u16 + 1));
        let remapped = chunk
            .remap_ids(|id| Some(BlockId(id.0 + 100)))
            .expect("every id present has a mapping");
        for x in 0..Chunk::SIZE {
            for y in 0..Chunk::SIZE {
                for z in 0..Chunk::SIZE {
                    assert_eq!(remapped.get(x, y, z).0, chunk.get(x, y, z).0 + 100);
                }
            }
        }
    }

    #[test]
    fn remap_ids_fails_the_whole_chunk_on_one_unmapped_id() {
        let chunk = Chunk::from_fn(|x, y, z| BlockId(((x + y + z) % 3) as u16 + 1));
        let remapped = chunk.remap_ids(|id| if id.0 == 2 { None } else { Some(id) });
        assert!(remapped.is_none());
    }

    #[test]
    fn is_empty_is_true_for_a_palette_chunk_with_no_solid_cells_left() {
        // No demotion: placing then breaking the one block that promoted the
        // chunk leaves it Palette-backed but logically empty. `is_empty` must
        // still report that correctly (it can't rely on the variant alone).
        let mut chunk = empty();
        set(&mut chunk, 1, 1, 1);
        assert!(matches!(chunk.storage, ChunkStorage::Palette { .. }));
        assert!(!chunk.is_empty());

        chunk.set(1, 1, 1, BlockId::AIR);
        assert!(matches!(chunk.storage, ChunkStorage::Palette { .. }));
        assert!(
            chunk.is_empty(),
            "every cell is air again, just not Uniform"
        );
    }

    /// Issue #341: the water half of the pass ([`NodeMesh`]).
    mod water {
        use super::*;
        use crate::registry::RenderPass;

        const WATER_NAME: &str = "cubara:water";

        fn material(name: &str, solid: bool, pass: RenderPass) -> (std::path::PathBuf, Material) {
            (
                std::path::PathBuf::from(format!("{name}.ron")),
                Material {
                    pass,
                    name: name.to_string(),
                    solid,
                    faces: Faces::All("any".to_string()),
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

        /// Stone (solid, `BlockId::STONE`), water, and a reed (the block
        /// `tuft`, named to sort after stone): neither solid nor water,
        /// which water shows a face toward as it does toward air.
        fn wet_registry() -> (BlockRegistry, BlockId, BlockId) {
            let registry = BlockRegistry::from_materials(vec![
                material("cubara:stone", true, RenderPass::Opaque),
                material(WATER_NAME, false, RenderPass::Water),
                material("cubara:tuft", false, RenderPass::Opaque),
            ])
            .expect("fixture registry is valid");
            assert_eq!(registry.id_of("cubara:stone"), Some(BlockId::STONE));
            let water = registry.id_of(WATER_NAME).expect("water");
            let reed = registry.id_of("cubara:tuft").expect("reed");
            assert!(registry.is_water(water) && !registry.is_solid(water));
            assert!(!registry.is_water(reed) && !registry.is_solid(reed));
            (registry, water, reed)
        }

        /// A mesh's quads as `(face, [x0, x1], [y0, y1], [z0, z1])`, sorted.
        type Quad = (Face, [u32; 2], [u32; 2], [u32; 2]);
        fn quads(mesh: &Mesh) -> Vec<Quad> {
            let span = |q: &[Vertex], k: fn(Vertex) -> u32| {
                let all = q.iter().map(|&v| k(v));
                [all.clone().min().unwrap(), all.max().unwrap()]
            };
            let mut out: Vec<Quad> = mesh
                .vertices
                .chunks(4)
                .map(|q| {
                    assert!(q.iter().all(|v| v.face() == q[0].face()));
                    (
                        q[0].face(),
                        span(q, Vertex::x),
                        span(q, Vertex::y),
                        span(q, Vertex::z),
                    )
                })
                .collect();
            out.sort_by_key(|&(f, x, y, z)| (f as u32, x, y, z));
            out
        }

        fn facing(mesh: &Mesh, face: Face) -> Vec<Quad> {
            quads(mesh).into_iter().filter(|q| q.0 == face).collect()
        }

        /// A pool: a stone floor four blocks thick, stone all round, and in
        /// the middle eight by eight columns of water four deep with air
        /// over them. The water's only neighbour that is neither water nor
        /// stone is the air above, so its mesh is the surface and nothing
        /// else -- one quad, not a face toward the floor or a wall. The
        /// floor and the walls draw their own faces toward the water, as
        /// they would toward air.
        #[test]
        fn water_shows_a_face_toward_air_and_no_other_way() {
            let (registry, water, _) = wet_registry();
            let pool = |x: usize, z: usize| (4..12).contains(&x) && (4..12).contains(&z);
            let wet = Chunk::from_fn(|x, y, z| match y {
                0..=3 => BlockId::STONE,
                4..=7 if pool(x, z) => water,
                4..=7 => BlockId::STONE,
                _ => BlockId::AIR,
            });
            let mesh = wet.build_node_mesh(&ctx(&registry));
            assert_eq!(
                quads(&mesh.water),
                vec![(Face::PosY, [4, 12], [8, 8], [4, 12])],
                "the surface, merged, and nothing under it"
            );
            assert_eq!(mesh.water.indices.len(), 6);
            assert!(mesh.water.is_grouped_by_face());

            // The same pool drained: the stone draws what it drew.
            let dry = Chunk::from_fn(|x, y, z| match y {
                0..=3 => BlockId::STONE,
                4..=7 if pool(x, z) => BlockId::AIR,
                4..=7 => BlockId::STONE,
                _ => BlockId::AIR,
            });
            let drained = dry.build_node_mesh(&ctx(&registry));
            assert!(drained.water.vertices.is_empty() && drained.water.indices.is_empty());
            assert_eq!(mesh.opaque.vertices, drained.opaque.vertices);
            assert_eq!(mesh.opaque.indices, drained.opaque.indices);
            // Which includes the floor under the water and the four walls
            // round it.
            let area = |face: Face, on: fn(&Quad) -> bool| -> u32 {
                facing(&mesh.opaque, face)
                    .iter()
                    .filter(|q| on(q))
                    .map(|q| {
                        (q.1[1] - q.1[0]).max(1)
                            * (q.2[1] - q.2[0]).max(1)
                            * (q.3[1] - q.3[0]).max(1)
                    })
                    .sum()
            };
            assert_eq!(
                area(Face::PosY, |q| q.2 == [4, 4]),
                8 * 8,
                "the pool's floor"
            );
            assert_eq!(area(Face::PosX, |q| q.1 == [4, 4]), 4 * 8, "its -x wall");
            // And `build_mesh` is that opaque mesh.
            assert_eq!(
                wet.build_mesh(&ctx(&registry)).vertices,
                mesh.opaque.vertices
            );
        }

        /// The done-when's own case: one cell of water with one of stone
        /// beside it. Between the two the stone has its face, toward the
        /// water, and the water has none; the water's other five sides are
        /// open and drawn.
        #[test]
        fn between_water_and_stone_the_face_is_the_stones() {
            let (registry, water, _) = wet_registry();
            let mut chunk = empty();
            chunk.set(5, 5, 5, water);
            chunk.set(6, 5, 5, BlockId::STONE);
            let mesh = chunk.build_node_mesh(&ctx(&registry));

            let stone = quads(&mesh.opaque);
            assert_eq!(stone.len(), 6, "every face of the stone");
            assert!(stone.contains(&(Face::NegX, [6, 6], [5, 6], [5, 6])));

            let wet = quads(&mesh.water);
            assert_eq!(wet.len(), 5);
            assert!(
                facing(&mesh.water, Face::PosX).is_empty(),
                "no water face against the stone"
            );
            for face in [Face::NegX, Face::PosY, Face::NegY, Face::PosZ, Face::NegZ] {
                assert_eq!(facing(&mesh.water, face).len(), 1, "{face:?}");
            }
        }

        /// Water shows through a reed as it does through air: a block that
        /// is neither water nor solid.
        #[test]
        fn water_shows_a_face_toward_a_block_that_is_neither_water_nor_solid() {
            let (registry, water, reed) = wet_registry();
            let mut chunk = empty();
            chunk.set(5, 5, 5, water);
            chunk.set(6, 5, 5, reed);
            chunk.set(4, 5, 5, water);
            let mesh = chunk.build_node_mesh(&ctx(&registry));
            assert_eq!(
                facing(&mesh.water, Face::PosX),
                vec![(Face::PosX, [6, 6], [5, 6], [5, 6])],
                "toward the reed, and not between the two cells of water"
            );
            assert!(facing(&mesh.water, Face::NegX)
                .iter()
                .all(|q| q.1 == [4, 4]));
            assert!(mesh.opaque.vertices.is_empty(), "a reed is not solid");
        }

        /// Decision 2. A column of water three cells tall standing in air.
        /// Its top face is lowered whole; of its sides, the top cell's upper
        /// edge is and nothing else; its bottom face is not.
        #[test]
        fn the_surface_is_lowered_and_the_upper_edge_of_the_sides_under_it() {
            let (registry, water, _) = wet_registry();
            let mut chunk = empty();
            for y in 4..7 {
                chunk.set(5, y, 5, water);
            }
            let mesh = chunk.build_node_mesh(&ctx(&registry)).water;
            let drop = WATER_SURFACE_DROP_16THS;
            assert_eq!(drop, 2, "issue #341 decision 2");
            for v in &mesh.vertices {
                let want = match v.face() {
                    Face::PosY => drop,
                    Face::NegY => 0,
                    // A side: only the corners on the column's top.
                    _ if v.y() == 7 => drop,
                    _ => 0,
                };
                assert_eq!(v.drop_16ths(), want, "{:?} at y {}", v.face(), v.y());
            }
            // Every vertex is where its cell's corner is: the drop is beside
            // the position, not in it.
            assert_eq!(
                facing(&mesh, Face::PosY),
                vec![(Face::PosY, [5, 6], [7, 7], [5, 6])]
            );
            assert_eq!(
                facing(&mesh, Face::NegY),
                vec![(Face::NegY, [5, 6], [4, 4], [5, 6])]
            );
            // No face between two cells of the column.
            assert_eq!(
                facing(&mesh, Face::PosY).len() + facing(&mesh, Face::NegY).len(),
                2
            );
            // Nothing but the drop, where an opaque vertex has its extras.
            for v in &mesh.vertices {
                assert_eq!(v.corner(), (false, false));
                assert_eq!(v.ao_width_log2(), 0);
                assert_eq!(v.parent(), None);
                assert!(!v.is_latent());
                assert_eq!(v.tex_layer(), 0);
            }
        }

        /// Two waters a block apart, the higher one over a bed that ends with
        /// it. All along the step and round its corner the lower one comes up to
        /// the foot of the higher one's side, so nothing of that bed shows
        /// between the two; everywhere else it is lowered.
        #[test]
        fn the_lower_of_two_waters_comes_up_to_the_foot_of_the_higher() {
            let (registry, water, _) = wet_registry();
            let pools = Chunk::from_fn(|x, y, z| match (x < 6 && z < 9, y) {
                (true, 0..=3) | (false, 0..=2) => BlockId::STONE,
                (true, 4) | (false, 3) => water,
                _ => BlockId::AIR,
            });
            let mesh = pools.build_node_mesh(&ctx(&registry)).water;
            let on_the_step = |v: &Vertex| (v.x() == 6 && v.z() <= 9) || (v.z() == 9 && v.x() <= 6);
            let mut met = 0;
            for v in &mesh.vertices {
                let want = match (v.face(), v.y()) {
                    (Face::PosY, 4) if on_the_step(v) => {
                        met += 1;
                        0
                    }
                    (Face::PosY, _) => WATER_SURFACE_DROP_16THS,
                    // The sides: the step's from the lower surface to the higher, and
                    // the chunk's own from the lower one's bed or the higher's.
                    (_, 5) => WATER_SURFACE_DROP_16THS,
                    (_, 4) if on_the_step(v) => 0,
                    (_, 4) if v.x() < 6 && v.z() < 9 => 0,
                    (_, 4) => WATER_SURFACE_DROP_16THS,
                    _ => 0,
                };
                assert_eq!(
                    v.drop_16ths(),
                    want,
                    "{:?} {} {} {}",
                    v.face(),
                    v.x(),
                    v.y(),
                    v.z()
                );
            }
            // One quad along either side of the step and one at its corner: what has the
            // same corners up is still one face.
            assert_eq!(met, 5, "corners on the step");
            // The whole of either surface, once.
            let area = |y: u32| -> u32 {
                let tops = facing(&mesh, Face::PosY);
                let at = tops.iter().filter(|q| q.2 == [y, y]);
                at.map(|q| (q.1[1] - q.1[0]) * (q.3[1] - q.3[0])).sum()
            };
            assert_eq!((area(4), area(5)), (256 - 54, 54));
        }

        /// The same where the higher water is the neighbour's, and only where it
        /// stands: at the border's corners and no farther in.
        #[test]
        fn a_neighbours_higher_water_is_met_at_the_border() {
            let (registry, water, _) = wet_registry();
            let inside = |v: i32| (0..16).contains(&v);
            let mesh = greedy_mesh_morph(
                [16; 3],
                [1; 3],
                |x, y, z| {
                    if y == 3 && inside(x) && inside(z) {
                        water
                    } else {
                        BlockId::AIR
                    }
                },
                |_, _, _| false,
                |_, _, _| false,
                |_, _, _| false,
                |x, y, z| match (x, y, z) {
                    (-1, 4, 0..=7) | (_, 3, _) => Beside::Water,
                    _ => Beside::Open,
                },
                &ctx(&registry),
                None,
                MeshLight::FULL,
            )
            .water;
            let mut met = std::collections::HashSet::new();
            for v in mesh.vertices.iter().filter(|v| v.face() == Face::PosY) {
                let up = v.x() == 0 && v.z() <= 8;
                let want = if up { 0 } else { WATER_SURFACE_DROP_16THS };
                assert_eq!(v.drop_16ths(), want, "at {} {}", v.x(), v.z());
                if up {
                    met.insert(v.z());
                }
            }
            assert!(met.contains(&0) && met.contains(&8), "{met:?}");
        }

        /// Water under a ceiling has no top face -- the stone above draws
        /// its underside -- but its surface is still where the cell above is
        /// not water, so its sides stop short of the ceiling.
        #[test]
        fn under_a_ceiling_the_sides_are_lowered_and_there_is_no_top_face() {
            let (registry, water, _) = wet_registry();
            let mut chunk = empty();
            chunk.set(5, 5, 5, water);
            chunk.set(5, 6, 5, BlockId::STONE);
            let mesh = chunk.build_node_mesh(&ctx(&registry));
            assert!(facing(&mesh.water, Face::PosY).is_empty());
            for v in &mesh.water.vertices {
                let side = !matches!(v.face(), Face::PosY | Face::NegY);
                let want = if side && v.y() == 6 {
                    WATER_SURFACE_DROP_16THS
                } else {
                    0
                };
                assert_eq!(v.drop_16ths(), want);
            }
            assert!(facing(&mesh.opaque, Face::NegY).contains(&(
                Face::NegY,
                [5, 6],
                [6, 6],
                [5, 6]
            )));
        }

        /// Decision 2's merge key. Up a column the top cell's side is
        /// lowered and the ones under it are not, so it is its own quad;
        /// along a row a cell with water over it is not lowered and its
        /// neighbour with air over it is, so they are two.
        #[test]
        fn faces_with_different_drops_never_merge() {
            let (registry, water, _) = wet_registry();
            // Two columns side by side along x: the first one cell tall, the
            // second two.
            let mut chunk = empty();
            chunk.set(5, 5, 5, water);
            chunk.set(6, 5, 5, water);
            chunk.set(6, 6, 5, water);
            let mesh = chunk.build_node_mesh(&ctx(&registry)).water;
            assert_eq!(
                facing(&mesh, Face::NegZ),
                vec![
                    (Face::NegZ, [5, 6], [5, 6], [5, 5]),
                    (Face::NegZ, [6, 7], [5, 6], [5, 5]),
                    (Face::NegZ, [6, 7], [6, 7], [5, 5]),
                ],
                "the lower row in two, and the upper cell apart from the one under it"
            );
            // Where the drops are equal the faces do merge: a slab of water
            // one cell deep has one quad a side.
            let slab = Chunk::from_fn(|_, y, _| if y == 3 { water } else { BlockId::AIR });
            let mesh = slab.build_node_mesh(&ctx(&registry)).water;
            assert_eq!(quads(&mesh).len(), 6);
            // And a deep one two: the row that holds the surface, and all
            // the rows under it together.
            let deep = Chunk::from_fn(|_, y, _| if y <= 9 { water } else { BlockId::AIR });
            let mesh = deep.build_node_mesh(&ctx(&registry)).water;
            assert_eq!(
                facing(&mesh, Face::PosX),
                vec![
                    (Face::PosX, [16, 16], [0, 9], [0, 16]),
                    (Face::PosX, [16, 16], [9, 10], [0, 16]),
                ]
            );
        }

        /// A node full of water. On its own it is a block of water in air:
        /// six sides. In a sea it has water on every side and below, and air
        /// above: the surface only -- no sheet of water between it and the
        /// node beside it. Under more water it draws nothing at all, and a
        /// bank beside it takes that side away too.
        #[test]
        fn at_a_nodes_border_the_neighbour_says_what_the_water_faces() {
            let (registry, water, _) = wet_registry();
            let chunk = uniform(water);
            let n = Chunk::SIZE as i32;
            let mesh_with = |beside: &dyn Fn(i32, i32, i32) -> Beside| {
                chunk
                    .build_mesh_morph(
                        &ctx(&registry),
                        |_, _, _| false,
                        |_, _, _| true,
                        |_, _, _| false,
                        beside,
                        None,
                    )
                    .water
            };

            let alone = mesh_with(&|_, _, _| Beside::Open);
            for face in Face::DRAW_ORDER {
                let want = if matches!(face, Face::PosY | Face::NegY) {
                    1
                } else {
                    2
                };
                assert_eq!(facing(&alone, face).len(), want, "{face:?}");
            }
            assert_eq!(
                chunk.build_node_mesh(&ctx(&registry)).water.vertices,
                alone.vertices
            );

            let in_a_sea = mesh_with(&|_, y, _| if y == n { Beside::Open } else { Beside::Water });
            assert_eq!(
                quads(&in_a_sea),
                vec![(Face::PosY, [0, 16], [16, 16], [0, 16])],
                "the surface and no wall of water"
            );
            assert!(in_a_sea
                .vertices
                .iter()
                .all(|v| v.drop_16ths() == WATER_SURFACE_DROP_16THS));

            let deep = mesh_with(&|_, _, _| Beside::Water);
            assert!(deep.vertices.is_empty() && deep.indices.is_empty());

            // Air on the +x side, under more water: that side is one quad,
            // and its upper edge is not a surface.
            let beside_air =
                mesh_with(&|x, _, _| if x == n { Beside::Open } else { Beside::Water });
            assert_eq!(
                quads(&beside_air),
                vec![(Face::PosX, [16, 16], [0, 16], [0, 16])]
            );
            assert!(beside_air.vertices.iter().all(|v| v.drop_16ths() == 0));

            // A bank on the -x side of the sea: nothing more than the sea's.
            let banked = mesh_with(&|x, y, _| {
                if y == n {
                    Beside::Open
                } else if x == -1 {
                    Beside::Solid
                } else {
                    Beside::Water
                }
            });
            assert_eq!(quads(&banked), quads(&in_a_sea));

            // Every cell asked about is one step outside on one axis, but in the row
            // over the node: there a corner of its surface asks all four columns
            // round it, also those that touch the node at an edge or a corner only.
            mesh_with(&|x, y, z| {
                let out = [x, y, z].iter().filter(|&&c| c == -1 || c == n).count();
                let within = [x, y, z].iter().filter(|&&c| (0..n).contains(&c)).count();
                assert_eq!(out + within, 3, "asked about ({x}, {y}, {z})");
                assert!(
                    out == 1 || (out > 1 && y == n),
                    "asked about ({x}, {y}, {z})"
                );
                Beside::Open
            });
        }

        /// The face between water and air is the water cell's, so the node
        /// that holds the water draws it. A node with air at its border and
        /// its neighbour's water beyond draws nothing there -- drawn by
        /// both, the face would be blended twice.
        #[test]
        fn a_node_does_not_draw_its_neighbours_water() {
            let none = |_: bool| false;
            // `a` outside and water, `b` inside and open, and the mirror.
            assert!(water_face(false, false, Some(Beside::Water), None, 0, none) == NO_WATER_FACE);
            assert!(water_face(false, false, None, Some(Beside::Water), 2, none) == NO_WATER_FACE);
            // The same pairs with the water inside are faces.
            assert_eq!(
                water_face(true, false, None, Some(Beside::Open), 0, none).sign,
                1
            );
            assert_eq!(
                water_face(false, true, Some(Beside::Open), None, 2, none).sign,
                -1
            );
            // And what the neighbour says overrides the air read there.
            assert!(water_face(true, false, None, Some(Beside::Water), 0, none) == NO_WATER_FACE);
            assert!(water_face(true, false, None, Some(Beside::Solid), 0, none) == NO_WATER_FACE);

            // Through the mesher: a reed at the border, so the pair is not
            // air on air, and water said to be beyond it.
            let (registry, _, reed) = wet_registry();
            let mut chunk = empty();
            chunk.set(0, 5, 5, reed);
            chunk.set(15, 5, 5, reed);
            let mesh = chunk.build_mesh_morph(
                &ctx(&registry),
                |_, _, _| false,
                |_, _, _| true,
                |_, _, _| false,
                |_, _, _| Beside::Water,
                None,
            );
            assert!(mesh.water.vertices.is_empty() && mesh.is_empty());
        }

        /// A coarse lattice: cells two blocks wide on block rows. The water
        /// mesh is in blocks like the opaque one, a cell's face two tiles
        /// wide, and the surface is lowered by the same two sixteenths of a
        /// block whatever the cell's width.
        #[test]
        fn a_coarse_lattice_has_its_water_in_blocks() {
            let (registry, water, _) = wet_registry();
            let mesh = greedy_mesh_morph(
                [4, 8, 4],
                [2, 1, 2],
                |x, y, z| {
                    let inside = (0..4).contains(&x) && (0..8).contains(&y) && (0..4).contains(&z);
                    match y {
                        _ if !inside => BlockId::AIR,
                        0..=1 => BlockId::STONE,
                        2..=4 if x < 2 => water,
                        _ => BlockId::AIR,
                    }
                },
                |_, _, _| false,
                |_, _, _| true,
                |_, _, _| false,
                // (The same water beside it, and none higher.)
                |_, y, _| if y < 5 { Beside::Water } else { Beside::Open },
                &ctx(&registry),
                None,
                MeshLight::FULL,
            )
            .water;
            assert_eq!(
                quads(&mesh),
                vec![
                    // Toward the dry half: the rows under the surface, and
                    // the row that holds it.
                    (Face::PosX, [4, 4], [2, 4], [0, 8]),
                    (Face::PosX, [4, 4], [4, 5], [0, 8]),
                    (Face::PosY, [0, 4], [5, 5], [0, 8]),
                ]
            );
            let top: Vec<&Vertex> = mesh
                .vertices
                .iter()
                .filter(|v| v.face() == Face::PosY)
                .collect();
            assert!(top
                .iter()
                .all(|v| v.drop_16ths() == WATER_SURFACE_DROP_16THS));
            let span = |of: fn((i32, i32)) -> i32| {
                let tiles = top.iter().map(|v| of(v.tile()));
                tiles.clone().max().unwrap_or(0) - tiles.min().unwrap_or(0)
            };
            assert_eq!(
                (span(|t| t.0), span(|t| t.1)),
                (8, 4),
                "one tile per block: 8 along z, 4 along x"
            );
        }
    }
}
