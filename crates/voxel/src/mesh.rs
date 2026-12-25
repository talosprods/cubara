//! CPU-side mesh data shared between world generation and the renderer.
//!
//! Pure data: this crate knows nothing about the GPU (`ARCHITECTURE.md` Rule 3/4),
//! so the world can be generated and meshed headlessly, with no adapter and no
//! `wgpu`. The matching `wgpu` vertex layout for [`Vertex`] lives with the code
//! that owns pipelines, in `cubara-render`.

use crate::light::MAX_LIGHT;
use crate::water::Sheet;

/// Which of the six axis-aligned directions a greedy-meshed face points.
///
/// 3 bits is enough to pack because a greedy-meshed voxel face is always
/// exactly one of these -- the shader looks the normal up from this rather
/// than carrying it as vertex data (`docs/PHASE1_ARCHITECTURE.md` §5.2).
#[repr(u8)]
#[derive(Copy, Clone, PartialEq, Eq, Hash, Debug)]
pub enum Face {
    PosX = 0,
    NegX = 1,
    PosY = 2,
    NegY = 3,
    PosZ = 4,
    NegZ = 5,
}

impl Face {
    /// The order [`Mesh::group_by_face`] puts a mesh's quads in, and so the
    /// order of [`Mesh::face_indices`]; a renderer drawing one run per stretch
    /// of directions that can face the camera reads it in the same order.
    ///
    /// No two directions of one axis are neighbours. A camera outside a
    /// node's box sees one direction of each axis, and from all eight corners
    /// two of those three are adjacent here: at most two runs, 1.75 on
    /// average. In `Face` order each axis's pair is adjacent, and the three
    /// seen are never: up to three runs, 2.5 on average.
    pub const DRAW_ORDER: [Face; 6] = [
        Face::PosX,
        Face::PosY,
        Face::PosZ,
        Face::NegY,
        Face::NegZ,
        Face::NegX,
    ];

    /// The face for a mesher axis (0=x, 1=y, 2=z) and sign (+1 or -1).
    pub fn from_axis_sign(axis: usize, sign: i8) -> Self {
        match (axis, sign) {
            (0, 1) => Face::PosX,
            (0, -1) => Face::NegX,
            (1, 1) => Face::PosY,
            (1, -1) => Face::NegY,
            (2, 1) => Face::PosZ,
            (2, -1) => Face::NegZ,
            _ => panic!("axis must be 0..3 and sign must be ±1 (got axis={axis}, sign={sign})"),
        }
    }

    /// The unit outward normal, for callers that need it as a vector (tests;
    /// anything off the GPU path). The shader has its own copy of this table.
    pub fn normal(self) -> [f32; 3] {
        match self {
            Face::PosX => [1.0, 0.0, 0.0],
            Face::NegX => [-1.0, 0.0, 0.0],
            Face::PosY => [0.0, 1.0, 0.0],
            Face::NegY => [0.0, -1.0, 0.0],
            Face::PosZ => [0.0, 0.0, 1.0],
            Face::NegZ => [0.0, 0.0, -1.0],
        }
    }

    fn from_bits(bits: u32) -> Self {
        match bits {
            0 => Face::PosX,
            1 => Face::NegX,
            2 => Face::PosY,
            3 => Face::NegY,
            4 => Face::PosZ,
            5 => Face::NegZ,
            other => panic!("invalid packed face bits: {other}"),
        }
    }
}

/// A position runs from 0 to 128, a level-3 node's 16 cells of 8 blocks:
/// eight bits an axis.
const POS_BITS: u32 = 8;
const POS_MASK: u32 = (1 << POS_BITS) - 1;
/// The largest node-local coordinate a vertex holds.
pub const MAX_POSITION: u32 = POS_MASK;
/// Word 0, above the position: the daylight at this corner and the daylight
/// the parent level shows there, a level each (`docs/LIGHT.md` §6.2).
const LIGHT_MASK: u32 = MAX_LIGHT as u32;
const SKY_SHIFT: u32 = 3 * POS_BITS;
const PARENT_SKY_SHIFT: u32 = SKY_SHIFT + 4;
const TEX_LAYER_BITS: u32 = 12;
const TEX_LAYER_MASK: u32 = (1 << TEX_LAYER_BITS) - 1;
const FACE_BITS: u32 = 3;
const FACE_MASK: u32 = 0b111;
const FACE_SHIFT: u32 = TEX_LAYER_BITS;
/// Word 1, above the face: this vertex is a corner of a latent riser, one
/// the distance morph opens from no height (`crate::voxel`). `mesh.wgsl`
/// scales its vertical crack seal by the morph factor, so unmorphed it stays
/// flat and morphed it seals like any riser, and counts its tile over the
/// rows the morph gives it ([`Vertex::tile`]).
const LATENT_BIT: u32 = 1 << (FACE_SHIFT + FACE_BITS);
const AO_SHIFT: u32 = FACE_SHIFT + FACE_BITS + 1;
const AO_MASK: u32 = 0b11;
/// Word 1, above the shade: the lamp light at this corner, a level, and
/// whether the face is of a block that gives light itself, so that the
/// level is its own (`docs/LIGHT.md` §6.4).
const BLOCK_LIGHT_SHIFT: u32 = AO_SHIFT + 2;
const GLOW_BIT: u32 = 1 << (BLOCK_LIGHT_SHIFT + 4);
/// Word 1's bits that nothing uses: the nine above the glow.
pub const FREE_BITS: u32 = !((GLOW_BIT << 1) - 1);
/// Matches `NodeIndexAllocator`'s `MAX_NODES` in `cubara-render`'s arena; 16
/// bits is generous headroom over that cap.
const NODE_INDEX_BITS: u32 = 16;
const NODE_INDEX_MASK: u32 = (1 << NODE_INDEX_BITS) - 1;
/// Which side of its quad a corner is on, along the two sweep axes
/// ([`Vertex::with_corner`]): one bit each, above the node index.
const CORNER_U_BIT: u32 = 1 << NODE_INDEX_BITS;
const CORNER_V_BIT: u32 = 1 << (NODE_INDEX_BITS + 1);
/// log2 of this face's cell width, for scaling its AO gradient
/// ([`Vertex::with_ao_width`]) -- `docs/PROPOSAL_LOD_TRANSITIONS.md` §3 R1's
/// "required alongside it" (issue #327, decision 5). Two bits: a level-3
/// node's horizontal cell is 8 blocks wide (log2 = 3), the widest this ever
/// needs to carry. 0 (the default every vertex starts at) means "AO already
/// spans one block" -- level 0, and every vertex nobody has called
/// `with_ao_width` on, read back unscaled.
const AO_WIDTH_BITS: u32 = 2;
const AO_WIDTH_SHIFT: u32 = NODE_INDEX_BITS + 2;
const AO_WIDTH_MASK: u32 = (1 << AO_WIDTH_BITS) - 1;
/// The widest cell [`Vertex::with_ao_width`] can record: 2 bits, so log2 up
/// to 3 (an 8-block cell, a level-3 node's horizontal width -- the widest R1b
/// ever asks for). A caller computing a wider log2 itself (e.g. `voxel.rs`'s
/// old isotropic `Chunk::build_mesh_lod`, whose downsample factor can reach
/// 16) clamps to this rather than overflowing the field.
pub const MAX_AO_WIDTH_LOG2: u32 = AO_WIDTH_MASK;
/// The distance morph (issue #380, the study of 2026-11-20; CDLOD
/// geomorphing): which level's morph band moves this vertex (2 bits) and how
/// far it moves, vertically, once fully morphed (10 bits, signed, in
/// [`MORPH_DELTA_STEP`]s) -- word 2's bits 20-21 and 22-31, the last of its
/// spare bits.
const MORPH_LEVEL_SHIFT: u32 = AO_WIDTH_SHIFT + AO_WIDTH_BITS;
const MORPH_LEVEL_MASK: u32 = 0b11;
const MORPH_DELTA_SHIFT: u32 = MORPH_LEVEL_SHIFT + 2;
const MORPH_DELTA_BITS: u32 = 32 - MORPH_DELTA_SHIFT;
/// The unit a morph delta is stored in, in blocks: a quarter block, so ten
/// bits reach 128 blocks either way. A column's top and the ends of a riser
/// move by whole blocks and are stored exactly; only the rows a riser is
/// split into by material in between are rounded, and they stay inside the
/// riser's plane. Chosen, not derived.
pub const MORPH_DELTA_STEP: f32 = 0.25;
/// A **water** vertex's drop (issue #341, decision 2): how far below its
/// lattice position the vertex is drawn, in sixteenths of a block -- word 2's
/// bits 20-23, the bits an opaque vertex's morph level and the low end of its
/// morph delta are in. The two never meet: a vertex is in a node's opaque
/// mesh or in its water mesh ([`NodeMesh`]), each drawn by its own shader,
/// and water takes no part in the distance morph (`crate::voxel`).
const DROP_SHIFT: u32 = MORPH_LEVEL_SHIFT;
const DROP_MASK: u32 = 0b1111;
/// The furthest [`Vertex::with_drop`] can lower a vertex: fifteen sixteenths
/// of a block.
pub const MAX_DROP_16THS: u32 = DROP_MASK;
/// How a **water** vertex's face runs (`docs/WATER_FLOW.md` §7.3), in the
/// rest of word 2 that an opaque vertex has its shade's width and its morph
/// in: how fast and which way ([`crate::water`]). 0 on water that stands,
/// which is so the vertex it always was.
const SPEED_SHIFT: u32 = NODE_INDEX_BITS + 2;
const SPEED_MASK: u32 = 0b11;
const FLOW_SHIFT: u32 = DROP_SHIFT + 4;
const FLOW_MASK: u32 = 0b1111;
/// The look of water that runs, in word 3, where an opaque vertex has its
/// parent's: how much foam is at this corner, how far it is drawn beside its
/// lattice point ([`Vertex::with_shift`], two signed fields), how much a top
/// runs there or in which lane a fall's face is, and of the whole face which
/// sheet of water it is and what stands beside it.
const FOAM_MASK: u32 = 0b1111;
const SHIFT_X_SHIFT: u32 = 4;
const SHIFT_Z_SHIFT: u32 = 9;
const SHIFT_MASK: u32 = 0b1_1111;
const SHEET_SHIFT: u32 = 14;
const SHEET_MASK: u32 = 0b11;
const LANE_SHIFT: u32 = 16;
const LANE_MASK: u32 = 0b1111;
const BESIDE_SHIFT: u32 = 20;
const BESIDE_MASK: u32 = 0xFF;
const THIN_SHIFT: u32 = 28;
const THIN_MASK: u32 = crate::water::MAX_THIN;
/// The furthest [`Vertex::with_shift`] can draw a vertex beside its lattice
/// point either way, in sixteenths of a block.
pub const MAX_SHIFT_16THS: i32 = 15;
/// Word 3, the colour morph ([`Vertex::with_parent`]): the parent level's
/// texture layer (as wide as the vertex's own), its openness in
/// [`PARENT_OPEN_STEPS`] steps, and whether the vertex has a parent at all.
const PARENT_LAYER_MASK: u32 = TEX_LAYER_MASK;
const PARENT_OPEN_SHIFT: u32 = TEX_LAYER_BITS;
const PARENT_OPEN_MASK: u32 = 0xFF;
const HAS_PARENT_BIT: u32 = 1 << (PARENT_OPEN_SHIFT + 8);
/// What a parent's openness is stored in: 255 steps of `0..=1`, so a
/// stored openness is within 1/510 of the true one -- under a tenth of one
/// /255 of colour at `mesh.wgsl`'s AO floor. Chosen, not derived.
pub const PARENT_OPEN_STEPS: f32 = 255.0;
/// Word 3, a vertex the watertight pass put on a quad's edge
/// ([`Vertex::with_own_openness`], `crate::watertight`): its own openness in
/// [`PARENT_OPEN_STEPS`] steps, bits 21-28, and bit 29 saying it is one. Its
/// corners' AO is in thirds and two bits; a point between two corners of a
/// shade ramp is not, so it carries the ramp's value there.
const OWN_OPEN_SHIFT: u32 = 21;
const OWN_OPEN_MASK: u32 = 0xFF;
const HAS_OWN_OPEN_BIT: u32 = 1 << 29;
const OWN_OPEN_BITS: u32 = (OWN_OPEN_MASK << OWN_OPEN_SHIFT) | HAS_OWN_OPEN_BIT;
/// Word 3, bits 30-31: the seal corner a vertex takes in a node **at rest**
/// -- one whose every vertex `mesh.wgsl` draws at morph factor 0
/// (`morph.wgsl`'s `node_at_rest`; per node, not per vertex) -- stored as
/// its XOR with [`Vertex::corner`], so a vertex nobody gives one is sealed
/// toward its corner everywhere ([`Vertex::with_rest_corner`], issue #469).
const REST_FLIP_SHIFT: u32 = 30;
const REST_FLIP_BITS: u32 = 3 << REST_FLIP_SHIFT;
/// Word 3's bits that are not the colour morph's: kept by
/// [`Vertex::with_parent`] and [`Vertex::without_parent`].
const NOT_PARENT_BITS: u32 = OWN_OPEN_BITS | REST_FLIP_BITS;

/// The largest morph delta a vertex can carry, in blocks.
pub const MAX_MORPH_DELTA: f32 = ((1i32 << (MORPH_DELTA_BITS - 1)) - 1) as f32 * MORPH_DELTA_STEP;

/// A single mesh vertex, packed into 16 bytes: node-local lattice position,
/// the light at it, texture-array layer, face direction, baked ambient
/// occlusion, the arena node it belongs to, and what the next coarser level
/// shows where the distance morph takes it
/// (`docs/PHASE1_ARCHITECTURE.md` §5.2/§5.3, `docs/LIGHT.md` §6.2).
///
/// **Who has which bits.** A vertex is of a node's opaque mesh or of its water
/// mesh ([`NodeMesh`]), and each has a shader of its own (`mesh.wgsl`,
/// `water.wgsl`). Where it is, the light it is in and which way it looks are
/// the same bits for both; of the rest each has what the other has no use for.
///
/// ```text
///         a block's vertex               a water vertex
/// word 0  x               0-7            the same
///         y               8-15           the same
///         z               16-23          the same
///         sky             24-27          the same
///         parent_sky      28-31          the same
/// word 1  tex_layer       0-11           0: its pipeline knows the one it has
///         face            12-14          the same
///         latent          15             0
///         ao              16-17          3, and nothing reads it
///         block_light     18-21          the same
///         glow            22             0
///         (free)          23-31          (free)
/// word 2  node_index      0-15           the same
///         corner_u        16             (free)
///         corner_v        17             (free)
///         ao_width_log2   18-19          speed           18-19
///         morph_level     20-21          drop_16ths      20-23
///         morph_delta     22-31          flow_dir        24-27
///                                        (free)          28-31
/// word 3  parent_layer    0-11           foam            0-3
///         parent_open     12-19          shift_x         4-8
///         has_parent      20             shift_z         9-13
///         own_open        21-28          sheet           14-15
///         has_own_open    29             run, or lane    16-19
///         rest_flip       30-31          beside          20-27
///                                        thin            28-31
/// ```
///
/// Of a water vertex: how far it is drawn under its place
/// ([`Vertex::with_drop`]), how its face runs ([`Vertex::with_flow`]), and how
/// it looks where it runs ([`Vertex::with_foam`], [`Vertex::with_shift`],
/// [`Vertex::with_sheet`], [`Vertex::with_run`], [`Vertex::with_lane`],
/// [`Vertex::with_beside`], [`Vertex::with_thin`]). Of water that stands words
/// 2 and 3 hold its node and its drop and nothing else.
///
/// A block's word 3 is the colour morph ([`Vertex::with_parent`]): the texture layer
/// and the openness ([`Vertex::openness`]) the parent level draws at this
/// vertex's fully morphed position. `mesh.wgsl` blends toward them by the
/// same factor that moves the vertex, so at the end of its band a node shows
/// its parent's colours as well as its parent's shape. It is a fourth word
/// rather than bits found in the other three because none were left there
/// when it came, and because the fourth word measured free on the M3 (an
/// A/B of a padded
/// 16-byte vertex against the 12-byte one, `--bench gate`, two rounds each:
/// ground 1,125 and 1,128 FPS against 1,130 and 1,125; hill 1,082 and 1,079
/// against 1,089 and 1,082).
///
/// **No tile coordinate is stored.** One tile is one block and the sampler
/// repeats, so a corner's tile follows from where it stands and which way
/// its face looks ([`Vertex::tile`]); that is what makes the texture tile
/// once per block across a merged face. The sixteen bits it took, and six
/// the positions did not need, are where the light is.
///
/// Positions are node-local, not world-space; placing a chunk in the world is
/// a GPU-side per-node origin add, keyed by `node_index` (word 2). That index
/// is unknown at mesh-build time -- it is assigned when a mesh lands in the
/// render arena -- so it starts at 0 from [`Vertex::new`] and is patched in
/// later with [`Vertex::with_node_index`].
///
/// `node_index` lives in vertex data rather than `@builtin(instance_index)`
/// because neither `first_instance` (via indirect multi-draw) nor the plain
/// `draw_indexed` instance-range fallback proved reliable across every real
/// backend tested in CI -- see §5.3 for the measured cross-platform failures
/// that led here.
#[repr(C)]
#[derive(Copy, Clone, PartialEq, Eq, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Vertex {
    packed0: u32,
    packed1: u32,
    packed2: u32,
    packed3: u32,
}

impl Vertex {
    /// `x`/`y`/`z` are node-local lattice coordinates, in blocks
    /// (0..=[`MAX_POSITION`]; a level-3 node reaches 128). `ao` is 0..=3
    /// (see the voxel crate's `vertex_ao`). The vertex is in full daylight
    /// and no lamp reaches it until [`with_sky`](Self::with_sky) and
    /// [`with_block_light`](Self::with_block_light) say otherwise.
    pub fn new(x: u32, y: u32, z: u32, ao: u32, face: Face, tex_layer: u32) -> Self {
        debug_assert!(
            x <= POS_MASK && y <= POS_MASK && z <= POS_MASK,
            "position out of range"
        );
        debug_assert!(ao <= AO_MASK, "ao out of range");
        debug_assert!(tex_layer <= TEX_LAYER_MASK, "texture layer out of range");
        let packed0 = x
            | (y << POS_BITS)
            | (z << (2 * POS_BITS))
            | (LIGHT_MASK << SKY_SHIFT)
            | (LIGHT_MASK << PARENT_SKY_SHIFT);
        let packed1 = tex_layer | ((face as u32) << FACE_SHIFT) | (ao << AO_SHIFT);
        Self {
            packed0,
            packed1,
            packed2: 0,
            packed3: 0,
        }
    }

    /// Returns a copy of this vertex with its arena node index set. Called
    /// once per vertex when a mesh is inserted into the render arena, since
    /// the index isn't known at mesh-build time.
    pub fn with_node_index(self, node_index: u32) -> Self {
        debug_assert!(node_index <= NODE_INDEX_MASK, "node index out of range");
        Self {
            packed2: (self.packed2 & !NODE_INDEX_MASK) | node_index,
            ..self
        }
    }

    /// Returns a copy of this vertex marked as its quad's corner on the
    /// high side of the first sweep axis (`u_max`) and of the second
    /// (`v_max`) -- for a face along axis `d`, the axes `(d + 1) % 3` and
    /// `(d + 2) % 3`. What lets `mesh.wgsl` push each corner a fraction of a
    /// pixel away from its quad, closing the cracks a greedy mesh's
    /// T-junctions leave (the sparkles of block 3.0a).
    pub fn with_corner(self, u_max: bool, v_max: bool) -> Self {
        let bits = if u_max { CORNER_U_BIT } else { 0 } | if v_max { CORNER_V_BIT } else { 0 };
        Self {
            packed2: (self.packed2 & !(CORNER_U_BIT | CORNER_V_BIT)) | bits,
            ..self
        }
    }

    /// The corner [`with_corner`](Self::with_corner) set: `(u_max, v_max)`.
    pub fn corner(self) -> (bool, bool) {
        (
            self.packed2 & CORNER_U_BIT != 0,
            self.packed2 & CORNER_V_BIT != 0,
        )
    }

    /// Returns a copy of this vertex sealed toward `(u_max, v_max)` in a
    /// node **at rest** -- one whose every vertex `mesh.wgsl` draws at
    /// morph factor 0 (`morph.wgsl`'s `node_at_rest`) -- and toward its
    /// [`corner`](Self::corner) in a node any part of which the morph moves
    /// (issue #469): the watertight pass's one direction for all copies of
    /// a plane vertex that the morph parts -- one position at rest, apart
    /// in its band. Per node, not per vertex: a face that straddles the
    /// band's start must not turn one corner in while its far corners have
    /// sunk (#469's low eye). Stored as the XOR with the corner (word 3,
    /// bits 30-31), so a vertex nobody gives one is sealed toward its
    /// corner everywhere. Set
    /// it after [`with_corner`](Self::with_corner): a later corner turns
    /// the rest corner with it.
    pub fn with_rest_corner(self, u_max: bool, v_max: bool) -> Self {
        let (cu, cv) = self.corner();
        let flip = u32::from(u_max != cu) | (u32::from(v_max != cv) << 1);
        Self {
            packed3: (self.packed3 & !REST_FLIP_BITS) | (flip << REST_FLIP_SHIFT),
            ..self
        }
    }

    /// The corner this vertex is sealed toward at rest
    /// ([`with_rest_corner`](Self::with_rest_corner)); its
    /// [`corner`](Self::corner) where none was set.
    pub fn rest_corner(self) -> (bool, bool) {
        let flip = (self.packed3 & REST_FLIP_BITS) >> REST_FLIP_SHIFT;
        let (cu, cv) = self.corner();
        (cu != (flip & 1 != 0), cv != (flip & 2 != 0))
    }

    /// Returns a copy of this vertex carrying `log2_width` (the log2 of this
    /// face's cell width in blocks) in word 2's spare bits 18-19, for
    /// `mesh.wgsl` to scale its AO gradient by -- without this, a coarse
    /// riser's AO band stays one block wide regardless of how many blocks
    /// its cell actually spans, so coarse rings read darker than their own
    /// blocks would (`docs/PROPOSAL_LOD_TRANSITIONS.md` §3 R1, issue #327
    /// decision 5). Independent of [`with_corner`]/[`with_node_index`]:
    /// setting any of the three keeps the other two.
    pub fn with_ao_width(self, log2_width: u32) -> Self {
        debug_assert!(log2_width <= AO_WIDTH_MASK, "ao width log2 out of range");
        Self {
            packed2: (self.packed2 & !(AO_WIDTH_MASK << AO_WIDTH_SHIFT))
                | (log2_width << AO_WIDTH_SHIFT),
            ..self
        }
    }

    /// The log2 cell width [`with_ao_width`](Self::with_ao_width) set; 0 (one
    /// block) for a vertex nobody has called it on.
    pub fn ao_width_log2(self) -> u32 {
        (self.packed2 >> AO_WIDTH_SHIFT) & AO_WIDTH_MASK
    }

    /// Returns a copy of this vertex that the distance morph moves (issue
    /// #380 study): `level` picks the morph band (`mesh.wgsl` reads the
    /// node's level's band), and `delta` is how far up (or down, negative)
    /// the vertex moves at a morph factor of 1, in blocks -- rounded to
    /// [`MORPH_DELTA_STEP`] and clamped to [`MAX_MORPH_DELTA`] either way.
    /// A delta of 0 is a vertex the morph leaves where it is.
    pub fn with_morph(self, level: u32, delta: f32) -> Self {
        debug_assert!(level <= MORPH_LEVEL_MASK, "morph level out of range");
        let max = (1i32 << (MORPH_DELTA_BITS - 1)) - 1;
        let q = ((delta / MORPH_DELTA_STEP).round() as i32).clamp(-max, max);
        let mask = (MORPH_LEVEL_MASK << MORPH_LEVEL_SHIFT) | (u32::MAX << MORPH_DELTA_SHIFT);
        Self {
            packed2: (self.packed2 & !mask)
                | ((level & MORPH_LEVEL_MASK) << MORPH_LEVEL_SHIFT)
                | ((q as u32) << MORPH_DELTA_SHIFT),
            ..self
        }
    }

    /// Returns a copy of this vertex marked as a corner of a latent riser
    /// ([`LATENT_BIT`]). Its tile then counts the rows the morph gives it
    /// ([`tile`](Self::tile)), so set its morph with it.
    pub fn with_latent(self, latent: bool) -> Self {
        Self {
            packed1: (self.packed1 & !LATENT_BIT) | if latent { LATENT_BIT } else { 0 },
            ..self
        }
    }

    /// Whether [`with_latent`](Self::with_latent) marked this vertex.
    pub fn is_latent(self) -> bool {
        self.packed1 & LATENT_BIT != 0
    }

    /// The morph band level [`with_morph`](Self::with_morph) set.
    pub fn morph_level(self) -> u32 {
        (self.packed2 >> MORPH_LEVEL_SHIFT) & MORPH_LEVEL_MASK
    }

    /// The vertical move at full morph, in blocks; 0 for a vertex nobody
    /// has called [`with_morph`](Self::with_morph) on. The arithmetic shift
    /// carries the sign, as `mesh.wgsl`'s does.
    pub fn morph_delta(self) -> f32 {
        ((self.packed2 as i32) >> MORPH_DELTA_SHIFT) as f32 * MORPH_DELTA_STEP
    }

    /// Returns a copy of this **water** vertex drawn `drop_16ths` sixteenths
    /// of a block below its lattice position (issue #341, decision 2: the
    /// water surface, and the upper edge of the water's sides beneath it).
    /// It overwrites the bits [`with_morph`](Self::with_morph) writes its
    /// level and the low end of its delta to, so a vertex has a drop or a
    /// morph, never both: debug builds refuse one whose morph delta reaches
    /// past the drop's bits. Set it before [`with_flow`](Self::with_flow),
    /// whose bits are among those.
    pub fn with_drop(self, drop_16ths: u32) -> Self {
        debug_assert!(drop_16ths <= MAX_DROP_16THS, "drop out of range");
        debug_assert!(
            self.packed2 >> (DROP_SHIFT + DROP_MASK.count_ones()) == 0,
            "a vertex has a drop or a morph, never both, and its drop before its flow"
        );
        Self {
            packed2: (self.packed2 & !(DROP_MASK << DROP_SHIFT))
                | ((drop_16ths & DROP_MASK) << DROP_SHIFT),
            ..self
        }
    }

    /// The drop [`with_drop`](Self::with_drop) set, in sixteenths of a
    /// block. Only a water vertex has one: in an opaque vertex these bits
    /// are its morph.
    pub fn drop_16ths(self) -> u32 {
        (self.packed2 >> DROP_SHIFT) & DROP_MASK
    }

    /// Returns a copy of this **water** vertex on a face that runs the way
    /// `flow_dir` ([`crate::water::FLOW`]; [`FALLING`](crate::water::FALLING)
    /// is down, and from [`SPREADING`](crate::water::SPREADING) on it is
    /// [`with_from_foot`](Self::with_from_foot)'s) at the speed `speed`
    /// ([`crate::water::WaterLook::speeds`]).
    /// Of water that runs over the ground the way belongs to the corner, as
    /// its foam does: from one corner to the next the one way goes over into
    /// the other (`water.wgsl`). What falls or spreads has one for a face.
    pub fn with_flow(self, flow_dir: u32, speed: u32) -> Self {
        debug_assert!(
            (flow_dir as usize) < crate::water::FLOW.len(),
            "no such way to run"
        );
        debug_assert!(speed <= crate::water::MAX_SPEED, "speed out of range");
        Self {
            packed2: (self.packed2 & !((FLOW_MASK << FLOW_SHIFT) | (SPEED_MASK << SPEED_SHIFT)))
                | ((flow_dir & FLOW_MASK) << FLOW_SHIFT)
                | ((speed & SPEED_MASK) << SPEED_SHIFT),
            ..self
        }
    }

    /// The way and the speed [`with_flow`](Self::with_flow) set: `(0, 0)` for
    /// water that stands. A water vertex's alone, like
    /// [`drop_16ths`](Self::drop_16ths).
    pub fn flow(self) -> (u32, u32) {
        (
            (self.packed2 >> FLOW_SHIFT) & FLOW_MASK,
            (self.packed2 >> SPEED_SHIFT) & SPEED_MASK,
        )
    }

    /// Returns a copy of this **water** vertex with `bits` in a field of its
    /// third word.
    fn with_run_bits(self, shift: u32, mask: u32, bits: u32) -> Self {
        Self {
            packed3: (self.packed3 & !(mask << shift)) | ((bits & mask) << shift),
            ..self
        }
    }

    /// Returns a copy of this **water** vertex with `foam` at it, 0 (none) to
    /// [`MAX_FOAM`](crate::water::MAX_FOAM). Each corner of a quad has its
    /// own, and it runs evenly between them.
    pub fn with_foam(self, foam: u32) -> Self {
        debug_assert!(foam <= crate::water::MAX_FOAM, "foam out of range");
        self.with_run_bits(0, FOAM_MASK, foam)
    }

    /// The foam [`with_foam`](Self::with_foam) set.
    pub fn foam(self) -> u32 {
        self.packed3 & FOAM_MASK
    }

    /// Returns a copy of this **water** vertex drawn `[x, z]` sixteenths of a
    /// block beside its lattice position, where water bends between two of
    /// them: over the lip of a fall, and out of the plane of the rock behind
    /// it.
    pub fn with_shift(self, [x, z]: [i32; 2]) -> Self {
        let within = |v: i32| v.abs() <= MAX_SHIFT_16THS;
        debug_assert!(within(x) && within(z), "shift out of range");
        self.with_run_bits(SHIFT_X_SHIFT, SHIFT_MASK, x as u32)
            .with_run_bits(SHIFT_Z_SHIFT, SHIFT_MASK, z as u32)
    }

    /// The shift [`with_shift`](Self::with_shift) set.
    pub fn shift(self) -> [i32; 2] {
        [SHIFT_X_SHIFT, SHIFT_Z_SHIFT].map(|shift| {
            let up = 32 - SHIFT_MASK.count_ones();
            ((self.packed3 >> shift) << up) as i32 >> up
        })
    }

    /// Returns a copy of this **water** vertex `halves` of a block, `[x, z]`,
    /// from where the water comes that spreads over its face from the foot of
    /// a fall ([`SPREADING`](crate::water::SPREADING)): its foam runs away
    /// from there, round the foot's ends too. That is a line a block and a
    /// half behind the foot, and as much shorter at its ends, so that the ways
    /// out turn evenly and there is one at the foot itself.
    ///
    /// In the bits of [`with_shift`](Self::with_shift): a pool lies on its
    /// lattice.
    pub fn with_from_foot(self, halves: [i32; 2]) -> Self {
        debug_assert!(halves != [0; 2], "on the line itself");
        self.with_shift(halves)
    }

    /// Returns a copy of this **water** vertex on a face that is a sheet of
    /// `sheet`. The same on a quad's four vertices.
    pub fn with_sheet(self, sheet: Sheet) -> Self {
        self.with_run_bits(SHEET_SHIFT, SHEET_MASK, sheet as u32)
    }

    /// The sheet [`with_sheet`](Self::with_sheet) set.
    pub fn sheet(self) -> Sheet {
        Sheet::ALL[(self.packed3 >> SHEET_SHIFT & SHEET_MASK) as usize]
    }

    /// Returns a copy of this **water** vertex of a top that runs `run` here,
    /// from 0, as still as a lake, to [`MAX_RUN`](crate::water::MAX_RUN), as
    /// water that falls: how much it has of its streaks, its dark and its
    /// opacity. Each corner has its own, and it runs evenly between them, so
    /// that nobody sees the line where a lake becomes a river or a river a
    /// fall.
    pub fn with_run(self, run: u32) -> Self {
        debug_assert!(run <= crate::water::MAX_RUN, "run out of range");
        self.with_run_bits(LANE_SHIFT, LANE_MASK, run)
    }

    /// The run [`with_run`](Self::with_run) set.
    pub fn run(self) -> u32 {
        self.lane()
    }

    /// Returns a copy of this **water** vertex on a face of a fall's column
    /// `lane`, any number: columns of different lanes show other strands and
    /// fall a little faster or slower. The same on a quad's four vertices. In
    /// the bits of [`with_run`](Self::with_run): what falls runs as much as
    /// water can.
    pub fn with_lane(self, lane: u32) -> Self {
        self.with_run_bits(LANE_SHIFT, LANE_MASK, lane)
    }

    /// The lane [`with_lane`](Self::with_lane) set, under
    /// [`LANES`](crate::water::LANES).
    pub fn lane(self) -> u32 {
        (self.packed3 >> LANE_SHIFT) & LANE_MASK
    }

    /// Returns a copy of this **water** vertex on a top face beside which
    /// ground stands out of the water where `beside` has a bit: of its sides
    /// -x, +x, -z and +z the lowest four, and of its corners -x-z, +x-z,
    /// -x+z and +x+z the four above. The same on a quad's four vertices.
    pub fn with_beside(self, beside: u8) -> Self {
        self.with_run_bits(BESIDE_SHIFT, BESIDE_MASK, u32::from(beside))
    }

    /// Returns a copy of this **water** vertex where the water is `thin`, 0
    /// (not at all) to [`MAX_THIN`](crate::water::MAX_THIN): the thinner the
    /// clearer. Each corner has its own, so a sheet fades out to its rim.
    pub fn with_thin(self, thin: u32) -> Self {
        debug_assert!(thin <= crate::water::MAX_THIN, "thin out of range");
        self.with_run_bits(THIN_SHIFT, THIN_MASK, thin)
    }

    /// The thinness [`with_thin`](Self::with_thin) set.
    pub fn thin(self) -> u32 {
        (self.packed3 >> THIN_SHIFT) & THIN_MASK
    }

    /// What [`with_beside`](Self::with_beside) set.
    pub fn beside(self) -> u8 {
        (self.packed3 >> BESIDE_SHIFT) as u8
    }

    /// Returns a copy of this vertex at node-local height `y` -- for a riser
    /// laid down with no height of its own, whose rows the morph opens
    /// ([`crate::voxel`]'s latent risers).
    pub fn with_y(self, y: u32) -> Self {
        debug_assert!(y <= POS_MASK, "position out of range");
        Self {
            packed0: (self.packed0 & !(POS_MASK << POS_BITS)) | (y << POS_BITS),
            ..self
        }
    }

    /// How open this vertex is, `0..=1`: what `mesh.wgsl` lights it by,
    /// `mix(ao_floor, 1, openness)`. Its baked AO ([`ao`](Self::ao), in
    /// thirds) scaled toward open by its cell width
    /// ([`ao_width_log2`](Self::ao_width_log2)): `1 - (1 - ao/3) / 2^width`,
    /// which is `mesh.wgsl`'s `mix(ao_floor_scaled, 1, ao/3)` written without
    /// the floor. The one place that number is written on the CPU.
    pub fn openness(self) -> f32 {
        if let Some(open) = self.own_openness() {
            return open;
        }
        let shade = 1.0 - self.ao() as f32 / 3.0;
        1.0 - shade / (1u32 << self.ao_width_log2()) as f32
    }

    /// Returns a copy of this vertex lit by `openness` (`0..=1`, stored to
    /// [`PARENT_OPEN_STEPS`]) rather than by its AO bits: a vertex the
    /// watertight pass put on a quad's edge (`crate::watertight`), where the
    /// quad's shade ramp is not a whole third. `mesh.wgsl` reads it in place
    /// of the AO bits; [`openness`](Self::openness) returns it.
    pub fn with_own_openness(self, openness: f32) -> Self {
        let open = (openness.clamp(0.0, 1.0) * PARENT_OPEN_STEPS).round() as u32;
        Self {
            packed3: (self.packed3 & !OWN_OPEN_BITS) | (open << OWN_OPEN_SHIFT) | HAS_OWN_OPEN_BIT,
            ..self
        }
    }

    /// What [`with_own_openness`](Self::with_own_openness) set, as stored;
    /// `None` for a vertex lit by its AO bits -- every corner of a quad.
    pub fn own_openness(self) -> Option<f32> {
        (self.packed3 & HAS_OWN_OPEN_BIT != 0)
            .then(|| ((self.packed3 >> OWN_OPEN_SHIFT) & OWN_OPEN_MASK) as f32 / PARENT_OPEN_STEPS)
    }

    /// Whether this vertex is one the watertight pass put on a quad's edge
    /// (`crate::watertight`) rather than a corner of a quad.
    pub fn is_inserted(self) -> bool {
        self.packed3 & HAS_OWN_OPEN_BIT != 0
    }

    /// Returns a copy of this vertex carrying what the parent level draws
    /// where the distance morph takes it (word 3): that face's texture
    /// `layer` and its `openness` (`0..=1`, [`openness`](Self::openness)),
    /// stored to [`PARENT_OPEN_STEPS`]. `mesh.wgsl` blends this vertex's
    /// colour and light toward them by its morph factor.
    pub fn with_parent(self, layer: u32, openness: f32) -> Self {
        debug_assert!(layer <= PARENT_LAYER_MASK, "parent layer out of range");
        let open = (openness.clamp(0.0, 1.0) * PARENT_OPEN_STEPS).round() as u32;
        Self {
            packed3: (self.packed3 & NOT_PARENT_BITS)
                | layer
                | (open << PARENT_OPEN_SHIFT)
                | HAS_PARENT_BIT,
            ..self
        }
    }

    /// Returns a copy of this vertex with no parent (the colour morph's bits
    /// of word 3 cleared): drawn in its own colours whatever its morph.
    pub fn without_parent(self) -> Self {
        Self {
            packed3: self.packed3 & NOT_PARENT_BITS,
            ..self
        }
    }

    /// What [`with_parent`](Self::with_parent) set: `(layer, openness)`,
    /// the openness as stored; `None` for a vertex with no parent.
    pub fn parent(self) -> Option<(u32, f32)> {
        (self.packed3 & HAS_PARENT_BIT != 0).then(|| {
            (
                self.packed3 & PARENT_LAYER_MASK,
                ((self.packed3 >> PARENT_OPEN_SHIFT) & PARENT_OPEN_MASK) as f32 / PARENT_OPEN_STEPS,
            )
        })
    }

    /// Returns a copy of this vertex in daylight of level `sky`
    /// (0..=[`MAX_LIGHT`]), where the parent level shows `parent_sky`
    /// (`docs/LIGHT.md` §6.2): `mesh.wgsl` goes from the one to the other
    /// over the finest level's band (`light_turned`).
    pub fn with_sky(self, sky: u32, parent_sky: u32) -> Self {
        debug_assert!(
            sky <= LIGHT_MASK && parent_sky <= LIGHT_MASK,
            "light out of range"
        );
        let mask = (LIGHT_MASK << SKY_SHIFT) | (LIGHT_MASK << PARENT_SKY_SHIFT);
        Self {
            packed0: (self.packed0 & !mask)
                | ((sky & LIGHT_MASK) << SKY_SHIFT)
                | ((parent_sky & LIGHT_MASK) << PARENT_SKY_SHIFT),
            ..self
        }
    }

    /// The daylight at this corner, a level: [`MAX_LIGHT`] under the open
    /// sky and for every vertex nobody has called
    /// [`with_sky`](Self::with_sky) on.
    pub fn sky(self) -> u32 {
        (self.packed0 >> SKY_SHIFT) & LIGHT_MASK
    }

    /// The daylight the parent level shows where this corner is.
    pub fn parent_sky(self) -> u32 {
        (self.packed0 >> PARENT_SKY_SHIFT) & LIGHT_MASK
    }

    /// Returns a copy of this vertex lit by lamps to `level`
    /// (0..=[`MAX_LIGHT`]). `glow`: its face is of a block that gives light
    /// itself, and `level` is that block's own (`docs/LIGHT.md` §6.4), so
    /// it is drawn at least that bright at every distance.
    pub fn with_block_light(self, level: u32, glow: bool) -> Self {
        debug_assert!(level <= LIGHT_MASK, "light out of range");
        let mask = (LIGHT_MASK << BLOCK_LIGHT_SHIFT) | GLOW_BIT;
        Self {
            packed1: (self.packed1 & !mask)
                | ((level & LIGHT_MASK) << BLOCK_LIGHT_SHIFT)
                | if glow { GLOW_BIT } else { 0 },
            ..self
        }
    }

    /// The lamp light at this corner, a level: 0 where no lamp reaches.
    pub fn block_light(self) -> u32 {
        (self.packed1 >> BLOCK_LIGHT_SHIFT) & LIGHT_MASK
    }

    /// Whether [`with_block_light`](Self::with_block_light) marked this
    /// vertex's face as one that gives light itself.
    pub fn glows(self) -> bool {
        self.packed1 & GLOW_BIT != 0
    }

    /// Returns a copy of this vertex drawn from texture layer `layer`.
    pub fn with_tex_layer(self, layer: u32) -> Self {
        debug_assert!(layer <= TEX_LAYER_MASK, "texture layer out of range");
        Self {
            packed1: (self.packed1 & !TEX_LAYER_MASK) | layer,
            ..self
        }
    }

    pub fn node_index(self) -> u32 {
        self.packed2 & NODE_INDEX_MASK
    }

    pub fn x(self) -> u32 {
        self.packed0 & POS_MASK
    }

    pub fn y(self) -> u32 {
        (self.packed0 >> POS_BITS) & POS_MASK
    }

    pub fn z(self) -> u32 {
        (self.packed0 >> (2 * POS_BITS)) & POS_MASK
    }

    pub fn ao(self) -> u32 {
        (self.packed1 >> AO_SHIFT) & AO_MASK
    }

    pub fn tex_layer(self) -> u32 {
        self.packed1 & TEX_LAYER_MASK
    }

    pub fn face(self) -> Face {
        Face::from_bits((self.packed1 >> FACE_SHIFT) & FACE_MASK)
    }

    /// This corner's tile coordinate, worked out from where it stands
    /// (`docs/LIGHT.md` §6.2): one tile is one block and the sampler
    /// repeats, so along each of a face's two axes the tile is the position
    /// with a sign, up to a whole number of tiles. A wall's row 0 is its
    /// top, so its second coordinate runs down; its first runs to the right
    /// of someone looking at the face from outside. The position is the one
    /// before the morph -- but for a latent riser, which has no rows until
    /// the morph opens it: its tile runs over the rows it has at full morph.
    /// `vertex_decode.wgsl`'s `vertex_tile` is this, and `mesh.wgsl` adds
    /// the latent riser's rows.
    pub fn tile(self) -> (i32, i32) {
        let (x, z) = (self.x() as i32, self.z() as i32);
        let y = if self.is_latent() {
            self.y() as i32 + self.morph_delta().round() as i32
        } else {
            self.y() as i32
        };
        match self.face() {
            Face::PosX => (-z, -y),
            Face::NegX => (z, -y),
            Face::PosY | Face::NegY => (z, x),
            Face::PosZ => (x, -y),
            Face::NegZ => (-x, -y),
        }
    }
}

/// An indexed triangle mesh ready to be uploaded to the GPU. Vertices are
/// node-local (see [`Vertex`]); world placement is a GPU-side per-node
/// origin, not a CPU translate.
#[derive(Default)]
pub struct Mesh {
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
    /// How many of `indices` face each way, in [`Face::DRAW_ORDER`], once
    /// [`group_by_face`](Self::group_by_face) has put them in that order: the
    /// first `face_indices[0]` indices are `DRAW_ORDER[0]` quads, and so on.
    ///
    /// What lets a renderer skip every face pointing away from the camera
    /// without running a vertex of it. All zero for a mesh that was never
    /// grouped, which a renderer must then draw whole.
    pub face_indices: [u32; 6],
    /// Where drops jump up from this water ([`crate::stream`]); none in any
    /// other mesh.
    pub splashes: Vec<crate::stream::Splash>,
    /// The torches that stand in this node, which are no faces of a block and
    /// have a model of their own ([`crate::torch`]). Only a finest node's
    /// blocks have any: a coarse one draws no block a player put.
    pub torches: Vec<crate::Torch>,
}

impl Mesh {
    pub fn triangle_count(&self) -> usize {
        self.indices.len() / 3
    }

    /// Reorder the quads so all of one [`Face`] direction come together, in
    /// [`Face::DRAW_ORDER`], and record the counts in `face_indices`. Every
    /// quad is six indices into four vertices of one face (what the greedy
    /// mesher emits); the order within a direction is kept.
    pub fn group_by_face(&mut self) {
        debug_assert_eq!(self.indices.len() % 6, 0, "a mesh of whole quads");
        let mut groups: [Vec<u32>; 6] = Default::default();
        for quad in self.indices.chunks(6) {
            let face = self.vertices[quad[0] as usize].face() as usize;
            groups[face].extend_from_slice(quad);
        }
        self.indices.clear();
        for (k, face) in Face::DRAW_ORDER.into_iter().enumerate() {
            let group = &groups[face as usize];
            self.face_indices[k] = group.len() as u32;
            self.indices.extend_from_slice(group);
        }
    }

    /// The mesher's quads, each its four corners in the mesher's order: every
    /// vertex of a mesh as the mesher makes it, and the leading ones of a
    /// watertight mesh (`crate::watertight`), whose vertices on edges all come
    /// after the quads' corners.
    pub fn quads(&self) -> std::slice::Chunks<'_, Vertex> {
        let corners = self
            .vertices
            .iter()
            .position(|v| v.is_inserted())
            .unwrap_or(self.vertices.len());
        debug_assert_eq!(corners % 4, 0, "four corners a quad");
        self.vertices[..corners].chunks(4)
    }

    /// Whether `face_indices` accounts for every index.
    pub fn is_grouped_by_face(&self) -> bool {
        self.face_indices.iter().map(|&n| n as usize).sum::<usize>() == self.indices.len()
    }
}

/// What one pass of the mesher makes of a node (issue #341, decision 1): the
/// faces of its solid blocks, and the faces of its water.
///
/// They are two meshes because they are drawn differently -- the opaque one
/// culled and front to back with depth, the water one blended after
/// everything opaque -- and one pass because both are read off the same
/// cells: a face is between two cells, and which mesh it belongs to, if
/// either, follows from the pair.
#[derive(Default)]
pub struct NodeMesh {
    /// Faces of solid blocks, toward anything that is not solid (air and
    /// water alike).
    pub opaque: Mesh,
    /// Faces of water cells toward cells that are neither water nor solid.
    /// Its vertices are water vertices ([`Vertex::with_drop`]).
    pub water: Mesh,
    /// Whether the node holds water that runs, at the finest level: its faces
    /// are not in `water` yet, [`crate::stream::lay`] adds them.
    pub runs: bool,
}

impl NodeMesh {
    /// Whether the node draws nothing at all.
    pub fn is_empty(&self) -> bool {
        self.opaque.indices.is_empty() && self.water.indices.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vertex_is_sixteen_bytes() {
        assert_eq!(std::mem::size_of::<Vertex>(), 16);
    }

    /// The distance morph's bits (issue #380's study) round-trip -- a
    /// negative delta through the arithmetic shift, a too-large one clamped,
    /// the latent flag -- and leave every other field as it was.
    /// Word 3 carries the parent's layer and openness (to 1/255) and
    /// leaves the other three words alone; a vertex without it has none.
    #[test]
    fn a_vertex_carries_its_parent_and_keeps_the_rest() {
        let base = Vertex::new(255, 7, 128, 2, Face::NegZ, 4095)
            .with_corner(true, false)
            .with_ao_width(3)
            .with_node_index(0xBEEF)
            .with_morph(2, -3.25);
        assert_eq!(base.parent(), None);
        for (layer, open) in [(0, 0.0), (17, 0.5), (4095, 1.0), (3, 0.123)] {
            let v = base.with_parent(layer, open);
            let (l, o) = v.parent().expect("a parent");
            assert_eq!(l, layer);
            assert!(
                (o - open).abs() <= 0.5 / PARENT_OPEN_STEPS + 1e-6,
                "{o} for {open}"
            );
            assert_eq!(
                (v.packed0, v.packed1, v.packed2),
                (base.packed0, base.packed1, base.packed2)
            );
        }
    }

    /// A vertex put on an edge carries its own openness (issue #469): it is
    /// what [`Vertex::openness`] returns, the colour morph's bits of word 3
    /// leave it alone both ways, and it leaves them alone.
    #[test]
    fn a_vertex_keeps_its_own_openness_beside_its_parent() {
        let base = Vertex::new(1, 2, 3, 0, Face::PosX, 9).with_ao_width(2);
        assert_eq!(base.own_openness(), None);
        assert!(!base.is_inserted());
        let v = base.with_own_openness(0.6);
        assert!(v.is_inserted());
        assert!((v.openness() - 0.6).abs() <= 0.5 / PARENT_OPEN_STEPS + 1e-6);
        let p = v.with_parent(17, 0.25);
        assert_eq!(p.own_openness(), v.own_openness());
        let (layer, open) = p.parent().expect("a parent");
        assert_eq!(layer, 17);
        assert!((open - 0.25).abs() <= 0.5 / PARENT_OPEN_STEPS + 1e-6);
        assert_eq!(p.without_parent().own_openness(), v.own_openness());
        assert_eq!(p.without_parent().parent(), None);
        // Set after the parent, it keeps the parent.
        let q = base.with_parent(17, 0.25).with_own_openness(0.6);
        assert_eq!(q.parent(), p.parent());
        assert_eq!(
            (q.packed0, q.packed1, q.packed2),
            (base.packed0, base.packed1, base.packed2)
        );
    }

    /// A vertex's rest corner (issue #469) is its corner until one is set;
    /// every one of the four round-trips from every corner, the colour
    /// morph and the own openness keep it both ways, and it leaves them
    /// and the other three words alone.
    #[test]
    fn a_vertex_keeps_its_rest_corner_beside_the_rest_of_word_3() {
        let corners = [(false, false), (true, false), (false, true), (true, true)];
        let base = Vertex::new(255, 7, 128, 2, Face::NegZ, 4095)
            .with_ao_width(3)
            .with_node_index(0xBEEF)
            .with_morph(2, -3.25);
        for corner in corners {
            let v = base.with_corner(corner.0, corner.1);
            assert_eq!(v.rest_corner(), corner, "none set");
            for rest in corners {
                let r = v.with_rest_corner(rest.0, rest.1);
                assert_eq!((r.corner(), r.rest_corner()), (corner, rest));
                assert_eq!(
                    (r.packed0, r.packed1, r.packed2),
                    (v.packed0, v.packed1, v.packed2)
                );
                let p = r.with_parent(17, 0.25).with_own_openness(0.6);
                assert_eq!(p.rest_corner(), rest);
                assert_eq!(p.without_parent().rest_corner(), rest);
                assert_eq!(p.parent().map(|(layer, _)| layer), Some(17));
                assert!(p.own_openness().is_some());
                // Set last, it keeps what is there; set back to the corner,
                // the vertex is as it was.
                let q = v.with_parent(17, 0.25).with_own_openness(0.6);
                let t = q.with_rest_corner(rest.0, rest.1);
                assert_eq!(
                    (t.parent(), t.own_openness()),
                    (q.parent(), q.own_openness())
                );
                assert_eq!(t.with_rest_corner(corner.0, corner.1), q);
            }
        }
    }

    /// The openness `mesh.wgsl` lights a vertex by: its AO in thirds, the
    /// shade a `2^width`-th as deep -- 0 for a dark corner of a block, 1 for
    /// an open one, and a dark corner of an 8-wide cell 7/8 open.
    #[test]
    fn openness_is_the_shaders_ao_without_the_floor() {
        let v = |ao, width| Vertex::new(0, 0, 0, ao, Face::PosY, 0).with_ao_width(width);
        assert_eq!(v(0, 0).openness(), 0.0);
        assert_eq!(v(3, 0).openness(), 1.0);
        assert!((v(1, 0).openness() - 1.0 / 3.0).abs() < 1e-6);
        assert_eq!(v(0, 3).openness(), 0.875);
        assert_eq!(v(3, 3).openness(), 1.0);
    }

    #[test]
    fn a_vertex_carries_its_morph_and_keeps_the_rest() {
        let base = Vertex::new(255, 7, 128, 2, Face::NegZ, 4095)
            .with_corner(true, false)
            .with_ao_width(3)
            .with_node_index(0xBEEF);
        for (level, delta) in [(0, 0.0), (1, -3.25), (2, 17.5), (3, -128.0)] {
            let v = base.with_morph(level, delta).with_latent(level % 2 == 1);
            assert_eq!(v.morph_level(), level);
            assert_eq!(v.morph_delta(), delta.max(-MAX_MORPH_DELTA));
            assert_eq!(v.is_latent(), level % 2 == 1);
            assert_eq!(
                (v.x(), v.y(), v.z(), v.ao(), v.face(), v.tex_layer()),
                (255, 7, 128, 2, Face::NegZ, 4095)
            );
            assert_eq!(
                (v.sky(), v.parent_sky(), v.block_light(), v.glows()),
                (MAX_LIGHT as u32, MAX_LIGHT as u32, 0, false)
            );
            assert_eq!(
                (v.corner(), v.ao_width_log2(), v.node_index()),
                ((true, false), 3, 0xBEEF)
            );
        }
        assert_eq!(base.with_morph(1, 1000.0).morph_delta(), MAX_MORPH_DELTA);
        assert_eq!(
            base.with_morph(1, 0.3).morph_delta(),
            0.25,
            "quarter blocks"
        );
        assert_eq!(base.with_y(9).y(), 9);
        assert_eq!(base.with_y(9).z(), 128);
    }

    #[test]
    fn pack_unpack_round_trips_every_field_at_its_limits() {
        let faces = [
            Face::PosX,
            Face::NegX,
            Face::PosY,
            Face::NegY,
            Face::PosZ,
            Face::NegZ,
        ];
        let cases: [(u32, u32, u32, u32, u32, u32); 4] = [
            (0, 0, 0, 0, 0, 0),
            (
                POS_MASK,
                POS_MASK,
                POS_MASK,
                AO_MASK,
                TEX_LAYER_MASK,
                NODE_INDEX_MASK,
            ),
            (17, 128, 255, 2, 4095, 12345),
            (1, 2, 3, 1, 1, 1),
        ];
        for (x, y, z, ao, tex_layer, node_index) in cases {
            for face in faces {
                let vertex = Vertex::new(x, y, z, ao, face, tex_layer).with_node_index(node_index);
                assert_eq!(vertex.x(), x, "x for {face:?}");
                assert_eq!(vertex.y(), y, "y for {face:?}");
                assert_eq!(vertex.z(), z, "z for {face:?}");
                assert_eq!(vertex.ao(), ao, "ao for {face:?}");
                assert_eq!(vertex.tex_layer(), tex_layer, "tex_layer for {face:?}");
                assert_eq!(vertex.face(), face, "face round-trip");
                assert_eq!(vertex.node_index(), node_index, "node_index for {face:?}");
            }
        }
    }

    /// The corner bits sit above the node index: setting either keeps the
    /// other, in both orders.
    #[test]
    fn corner_and_node_index_keep_each_other() {
        let v = Vertex::new(1, 2, 3, 1, Face::PosZ, 7);
        let a = v.with_corner(true, false).with_node_index(NODE_INDEX_MASK);
        assert_eq!(
            (a.corner(), a.node_index()),
            ((true, false), NODE_INDEX_MASK)
        );
        let b = v.with_node_index(12345).with_corner(false, true);
        assert_eq!((b.corner(), b.node_index()), ((false, true), 12345));
        assert_eq!(b.with_corner(true, true).corner(), (true, true));
        assert_eq!(v.corner(), (false, false));
    }

    /// `ao_width_log2` sits above the corner bits, above the node index:
    /// setting any one of the three keeps the other two, in every order --
    /// what R1c's AO-width scaling depends on not disturbing the crack-seal
    /// corner bits (#321) or the node index a mesh gets stamped with on
    /// arena insertion.
    #[test]
    fn ao_width_corner_and_node_index_all_keep_each_other() {
        let v = Vertex::new(1, 2, 3, 1, Face::PosZ, 7);
        let a = v
            .with_ao_width(3)
            .with_corner(true, false)
            .with_node_index(NODE_INDEX_MASK);
        assert_eq!(
            (a.ao_width_log2(), a.corner(), a.node_index()),
            (3, (true, false), NODE_INDEX_MASK)
        );
        let b = v
            .with_node_index(12345)
            .with_corner(false, true)
            .with_ao_width(2);
        assert_eq!(
            (b.ao_width_log2(), b.corner(), b.node_index()),
            (2, (false, true), 12345)
        );
        assert_eq!(v.ao_width_log2(), 0, "default is 0 (one block)");
        assert_eq!(b.with_ao_width(0).ao_width_log2(), 0);
    }

    #[test]
    fn fields_do_not_bleed_into_each_other() {
        // Set only one field at a time to a nonzero value; every other field
        // must read back as zero -- proves the bit ranges don't overlap.
        // The light is read too: with the sky taken out of a vertex its
        // words are zero but for the one field.
        let dark = |v: Vertex| v.with_sky(0, 0);
        let rest = |v: Vertex| {
            [
                v.x(),
                v.y(),
                v.z(),
                v.ao(),
                v.tex_layer(),
                v.sky(),
                v.parent_sky(),
                v.block_light(),
                u32::from(v.glows()),
                u32::from(v.is_latent()),
                v.node_index(),
            ]
        };
        let only = |v: Vertex, at: usize, value: u32| {
            let mut want = [0; 11];
            want[at] = value;
            assert_eq!(rest(v), want, "field {at}");
            assert_eq!(v.face(), Face::PosX, "field {at}");
            assert_eq!(v.packed1 & FREE_BITS, 0, "field {at}: a bit nobody owns");
        };
        only(
            dark(Vertex::new(POS_MASK, 0, 0, 0, Face::PosX, 0)),
            0,
            POS_MASK,
        );
        only(
            dark(Vertex::new(0, POS_MASK, 0, 0, Face::PosX, 0)),
            1,
            POS_MASK,
        );
        only(
            dark(Vertex::new(0, 0, POS_MASK, 0, Face::PosX, 0)),
            2,
            POS_MASK,
        );
        only(
            dark(Vertex::new(0, 0, 0, AO_MASK, Face::PosX, 0)),
            3,
            AO_MASK,
        );
        only(
            dark(Vertex::new(0, 0, 0, 0, Face::PosX, TEX_LAYER_MASK)),
            4,
            TEX_LAYER_MASK,
        );
        let none = dark(Vertex::new(0, 0, 0, 0, Face::PosX, 0));
        only(none.with_sky(LIGHT_MASK, 0), 5, LIGHT_MASK);
        only(none.with_sky(0, LIGHT_MASK), 6, LIGHT_MASK);
        only(none.with_block_light(LIGHT_MASK, false), 7, LIGHT_MASK);
        only(none.with_block_light(0, true), 8, 1);
        only(none.with_latent(true), 9, 1);
        only(none.with_node_index(NODE_INDEX_MASK), 10, NODE_INDEX_MASK);
    }

    /// `docs/LIGHT.md` §6.2: a vertex is made in full daylight with no lamp
    /// on it, which is the light every picture had before light was worked
    /// out; each of the four light fields holds every level, and setting one
    /// leaves the others and the rest of the vertex as they were.
    #[test]
    fn a_vertex_starts_in_full_light_and_carries_what_it_is_given() {
        let base = Vertex::new(POS_MASK, 7, 128, AO_MASK, Face::NegZ, TEX_LAYER_MASK)
            .with_latent(true)
            .with_corner(true, false)
            .with_node_index(0xBEEF);
        let light = |v: Vertex| (v.sky(), v.parent_sky(), v.block_light(), v.glows());
        assert_eq!(light(base), (15, 15, 0, false), "full, and no lamp");
        assert_eq!(
            base.packed0 >> 24,
            0xFF,
            "word 0: sky:4 parent_sky:4 on top"
        );
        for level in 0..=LIGHT_MASK {
            let other = LIGHT_MASK - level;
            let v = base.with_sky(level, other);
            assert_eq!(light(v), (level, other, 0, false));
            assert_eq!((v.packed0 >> 24) & 0xF, level, "bits 24-27 of word 0");
            assert_eq!(v.packed0 >> 28, other, "bits 28-31 of word 0");
            let w = v.with_block_light(other, level % 2 == 0);
            assert_eq!(light(w), (level, other, other, level % 2 == 0));
            assert_eq!((w.packed1 >> 18) & 0xF, other, "bits 18-21 of word 1");
            assert_eq!((w.packed1 >> 22) & 1, u32::from(level % 2 == 0), "bit 22");
            assert_eq!(w.packed1 & FREE_BITS, 0, "the nine bits above stay free");
            assert_eq!(FREE_BITS.count_ones(), 9);
            assert_eq!(
                (w.x(), w.y(), w.z(), w.ao(), w.face(), w.tex_layer()),
                (POS_MASK, 7, 128, AO_MASK, Face::NegZ, TEX_LAYER_MASK)
            );
            assert!(w.is_latent());
            assert_eq!((w.packed2, w.packed3), (base.packed2, base.packed3));
            // Taken back, it is the vertex it was.
            assert_eq!(w.with_block_light(0, false).with_sky(15, 15), base);
        }
    }

    /// `docs/LIGHT.md` §6.2's table: the tile of a corner is its position
    /// with a sign. A wall's tile runs down and to the right of someone who
    /// looks at it from outside; a latent riser's counts the rows the morph
    /// gives it, since it has none of its own.
    #[test]
    fn a_tile_is_where_the_corner_stands() {
        let at = |face| Vertex::new(3, 5, 9, 3, face, 0);
        assert_eq!(at(Face::PosX).tile(), (-9, -5));
        assert_eq!(at(Face::NegX).tile(), (9, -5));
        assert_eq!(at(Face::PosY).tile(), (9, 3));
        assert_eq!(at(Face::NegY).tile(), (9, 3));
        assert_eq!(at(Face::PosZ).tile(), (3, -5));
        assert_eq!(at(Face::NegZ).tile(), (-3, -5));
        // A vertex the morph moves keeps the tile of where it was meshed.
        let moved = at(Face::PosX).with_morph(1, 4.0);
        assert_eq!(moved.tile(), (-9, -5));
        // A latent riser's top and foot stand in one row and are tiles apart.
        let (top, foot) = (
            moved.with_latent(true),
            at(Face::PosX).with_morph(1, -2.0).with_latent(true),
        );
        assert_eq!((top.tile(), foot.tile()), ((-9, -9), (-9, -3)));
    }

    #[test]
    fn face_from_axis_sign_covers_all_six_directions() {
        assert_eq!(Face::from_axis_sign(0, 1), Face::PosX);
        assert_eq!(Face::from_axis_sign(0, -1), Face::NegX);
        assert_eq!(Face::from_axis_sign(1, 1), Face::PosY);
        assert_eq!(Face::from_axis_sign(1, -1), Face::NegY);
        assert_eq!(Face::from_axis_sign(2, 1), Face::PosZ);
        assert_eq!(Face::from_axis_sign(2, -1), Face::NegZ);
    }

    /// Issue #341, decision 2: a water vertex's drop is word 2's bits 20-23,
    /// and setting it leaves the fields `water.wgsl` reads beside it alone --
    /// the position, the face and the node index, each at its limit.
    #[test]
    fn a_water_vertex_carries_its_drop_and_keeps_the_rest() {
        let base = Vertex::new(POS_MASK, POS_MASK, POS_MASK, AO_MASK, Face::NegZ, 0)
            .with_node_index(NODE_INDEX_MASK);
        assert_eq!(base.drop_16ths(), 0, "no drop until one is set");
        for drop in [0, 1, 2, 8, MAX_DROP_16THS] {
            let v = base.with_drop(drop);
            assert_eq!(v.drop_16ths(), drop);
            assert_eq!((v.packed2 >> 20) & 0xF, drop, "bits 20-23 of word 2");
            assert_eq!(
                v.packed2 & !(0xF << 20),
                base.packed2,
                "and no other bit of word 2"
            );
            assert_eq!(
                (v.packed0, v.packed1, v.packed3),
                (base.packed0, base.packed1, base.packed3)
            );
            assert_eq!(v.node_index(), NODE_INDEX_MASK);
        }
        // Set twice, the second drop replaces the first.
        assert_eq!(base.with_drop(MAX_DROP_16THS).with_drop(2).drop_16ths(), 2);
    }

    /// Why the drop is a water vertex's alone: it is in the bits an opaque
    /// vertex's morph is in, so a morph reads back as a drop (and the other
    /// way round). A vertex is one or the other by the mesh it is in.
    #[test]
    fn the_drop_is_in_the_bits_an_opaque_vertex_morphs_with() {
        let morphed = Vertex::new(0, 0, 0, 0, Face::PosY, 0).with_morph(3, 0.25);
        assert_eq!(
            morphed.drop_16ths(),
            3 | (1 << 2),
            "the level, and the delta's lowest bits above it"
        );
        let dropped = Vertex::new(0, 0, 0, 0, Face::PosY, 0).with_drop(2);
        assert_eq!(dropped.morph_level(), 2, "and a drop reads back as a level");
    }

    /// What a water vertex carries, its light and what its look is made of, has
    /// the bits [`Vertex`]'s table gives it and none of another's: each field
    /// set to all it can be changes those alone, on top of all the others it
    /// leaves them what they were, and taken back it leaves the vertex it was.
    #[test]
    fn what_a_water_vertex_carries_does_not_overlap() {
        use crate::water::{FALLING, LANES, MAX_FOAM, MAX_SPEED, MAX_THIN};
        // In no light, so that every field is 0 until it is set.
        let still = Vertex::new(1, 2, 3, 3, Face::PosZ, 0).with_sky(0, 0);
        let read = |v: Vertex| {
            let ((way, speed), [x, z]) = (v.flow(), v.shift());
            let (sheet, lane, thin) = (v.sheet() as i32, v.lane() as i32, v.thin() as i32);
            let run = [v.foam() as i32, x, z, sheet, lane, thin];
            let place = [v.node_index(), v.drop_16ths(), way, speed].map(|v| v as i32);
            let light = [v.sky(), v.parent_sky(), v.block_light()];
            (place, run, v.beside(), light)
        };
        // In the order they are read; the drop before the flow, as it asks.
        // With each, its word and its bits there.
        type Set = fn(Vertex, bool) -> Vertex;
        let sets: [(Set, usize, u32); 13] = [
            (
                |v, on| v.with_node_index(if on { NODE_INDEX_MASK } else { 0 }),
                2,
                0x0000_FFFF,
            ),
            (
                |v, on| v.with_drop(if on { MAX_DROP_16THS } else { 0 }),
                2,
                0x00F0_0000,
            ),
            (
                |v, on| v.with_flow(if on { FALLING } else { 0 }, if on { MAX_SPEED } else { 0 }),
                2,
                0x0F0C_0000,
            ),
            (
                |v, on| v.with_foam(if on { MAX_FOAM } else { 0 }),
                3,
                0x0000_000F,
            ),
            (
                |v, on| v.with_shift([if on { MAX_SHIFT_16THS } else { 0 }, v.shift()[1]]),
                3,
                0x0000_01F0,
            ),
            (
                |v, on| v.with_shift([v.shift()[0], if on { -MAX_SHIFT_16THS } else { 0 }]),
                3,
                0x0000_3E00,
            ),
            (
                |v, on| v.with_sheet(if on { Sheet::Mist } else { Sheet::Water }),
                3,
                0x0000_C000,
            ),
            (
                |v, on| v.with_lane(if on { LANES - 1 } else { 0 }),
                3,
                0x000F_0000,
            ),
            (
                |v, on| v.with_beside(if on { u8::MAX } else { 0 }),
                3,
                0x0FF0_0000,
            ),
            (
                |v, on| v.with_thin(if on { MAX_THIN } else { 0 }),
                3,
                0xF000_0000,
            ),
            (
                |v, on| v.with_sky(if on { LIGHT_MASK } else { 0 }, v.parent_sky()),
                0,
                0x0F00_0000,
            ),
            (
                |v, on| v.with_sky(v.sky(), if on { LIGHT_MASK } else { 0 }),
                0,
                0xF000_0000,
            ),
            (
                |v, on| v.with_block_light(if on { LIGHT_MASK } else { 0 }, false),
                1,
                0x003C_0000,
            ),
        ];
        let words = |v: Vertex| bytemuck::cast::<Vertex, [u32; 4]>(v);
        let nothing = ([0; 4], [0; 6], 0, [0; 3]);
        assert_eq!(read(still), nothing);
        let most = [MAX_FOAM as i32, 15, -15, 3, 15, MAX_THIN as i32];
        let place = [NODE_INDEX_MASK, MAX_DROP_16THS, FALLING, MAX_SPEED].map(|v| v as i32);
        let (mut all, mut taken) = (still, [0u32; 4]);
        for (i, (set, word, bits)) in sets.into_iter().enumerate() {
            let alone = set(still, true);
            assert_eq!(set(alone, false), still, "field {i} taken back");
            for (w, (now, was)) in std::iter::zip(words(alone), words(still)).enumerate() {
                let its = if w == word { bits } else { 0 };
                assert_eq!(
                    (now ^ was) & !its,
                    0,
                    "field {i}: another's bits in word {w}"
                );
            }
            assert_eq!(
                taken[word] & bits,
                0,
                "field {i}: the table gives them twice"
            );
            taken[word] |= bits;
            // The drop is set before the flow, so not on top of all.
            all = set(all, true);
        }
        assert_eq!(read(all), (place, most, u8::MAX, [LIGHT_MASK; 3]));
        for (i, (set, ..)) in sets.into_iter().enumerate().filter(|(i, _)| *i != 1) {
            let without = set(all, false);
            assert_ne!(without, all, "field {i} was there");
            assert_eq!(set(without, true), all, "field {i} alone is gone");
        }
        // What is nobody's in the table stays 0, and where the vertex is and
        // which way it looks is as it was.
        assert_eq!(FREE_BITS, 0xFF80_0000);
        assert_eq!(words(all)[1] & FREE_BITS, 0);
        assert_eq!(words(all)[2] & 0xF003_0000, 0);
        let is = |v: Vertex| (v.x(), v.y(), v.z(), v.ao(), v.face(), v.tex_layer());
        assert_eq!(
            (is(all), is(still)),
            (is(still), (1, 2, 3, 3, Face::PosZ, 0))
        );
        assert!(!all.glows() && !all.is_latent());
    }
}
