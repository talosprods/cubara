//! CPU-side mesh data shared between world generation and the renderer.
//!
//! Pure data: this crate knows nothing about the GPU (`ARCHITECTURE.md` Rule 3/4),
//! so the world can be generated and meshed headlessly, with no adapter and no
//! `wgpu`. The matching `wgpu` vertex layout for [`Vertex`] lives with the code
//! that owns pipelines, in `cubara-render`.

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

const POS_BITS: u32 = 10;
const POS_MASK: u32 = (1 << POS_BITS) - 1;
const AO_MASK: u32 = 0b11;
const TEX_LAYER_BITS: u32 = 12;
const TEX_LAYER_MASK: u32 = (1 << TEX_LAYER_BITS) - 1;
const FACE_BITS: u32 = 3;
const FACE_MASK: u32 = 0b111;
const EXTENT_BITS: u32 = 8;
const EXTENT_MASK: u32 = (1 << EXTENT_BITS) - 1;
const FACE_SHIFT: u32 = TEX_LAYER_BITS;
const U_SHIFT: u32 = TEX_LAYER_BITS + FACE_BITS;
const V_SHIFT: u32 = TEX_LAYER_BITS + FACE_BITS + EXTENT_BITS;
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
/// Word 1's one spare bit: this vertex is a corner of a latent riser, one
/// the distance morph opens from no height (`crate::voxel`). `mesh.wgsl`
/// scales its vertical crack seal by the morph factor, so unmorphed it stays
/// flat and morphed it seals like any riser.
const LATENT_BIT: u32 = 1 << 31;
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
/// Word 3's bits 21-30, the envelope ([`Vertex::with_rise`], issue #423):
/// how far a top face rises, in whole blocks, when its node is drawn late
/// -- to the highest column under the face. Ten bits, unsigned.
const RISE_SHIFT: u32 = PARENT_OPEN_SHIFT + 9;
const RISE_BITS: u32 = 10;
const RISE_MASK: u32 = (1 << RISE_BITS) - 1;
/// The largest rise [`Vertex::with_rise`] can carry, in blocks: more than
/// the world's whole height range (`cubara_world::WorldGen`'s columns stand
/// within a few hundred blocks; `cubara_world`'s
/// `no_rise_is_cut_short_anywhere_the_generator_reaches` holds it), so a
/// rise is never cut short in practice.
pub const MAX_RISE: u32 = RISE_MASK;
/// Word 3's bits that are not the envelope's: what the colour morph owns.
const PARENT_BITS: u32 = !(RISE_MASK << RISE_SHIFT);

/// The largest morph delta a vertex can carry, in blocks.
pub const MAX_MORPH_DELTA: f32 = ((1i32 << (MORPH_DELTA_BITS - 1)) - 1) as f32 * MORPH_DELTA_STEP;

/// A single mesh vertex, packed into 16 bytes: node-local lattice position,
/// baked ambient occlusion, texture-array layer, face direction, this
/// vertex's own texel-tile coordinate, the arena node it belongs to, and
/// what the next coarser level shows where the distance morph takes it
/// (`docs/PHASE1_ARCHITECTURE.md` §5.2/§5.3).
///
/// ```text
/// word 0:  x:10  y:10  z:10  ao:2
/// word 1:  tex_layer:12  face:3  u:8  v:8  latent:1
/// word 2:  node_index:16  corner_u:1  corner_v:1  ao_width_log2:2  morph_level:2  morph_delta:10
/// word 3:  parent_layer:12  parent_open:8  has_parent:1  rise:10  (1 spare)
/// ```
///
/// Word 3 is the colour morph ([`Vertex::with_parent`]): the texture layer
/// and the openness ([`Vertex::openness`]) the parent level draws at this
/// vertex's fully morphed position. `mesh.wgsl` blends toward them by the
/// same factor that moves the vertex, so at the end of its band a node shows
/// its parent's colours as well as its parent's shape. It is a fourth word
/// rather than bits found in the other three because none are left there,
/// and because the fourth word measured free on the M3 (an A/B of a padded
/// 16-byte vertex against the 12-byte one, `--bench gate`, two rounds each:
/// ground 1,125 and 1,128 FPS against 1,130 and 1,125; hill 1,082 and 1,079
/// against 1,089 and 1,082).
///
/// `u`/`v` are *this vertex's* coordinate -- 0 or the greedy quad's extent,
/// depending on which of the four corners it is -- not a value shared by the
/// whole quad. That is what makes the texture tile once per grid cell across
/// a merged face: each corner samples at its own integer tile coordinate.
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
    /// `x`/`y`/`z` are node-local lattice coordinates (0..=1023 fits; a full
    /// chunk only ever uses 0..=16). `ao` is 0..=3 (see the voxel crate's
    /// `vertex_ao`). `u`/`v` are this corner's own tile coordinate.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        x: u32,
        y: u32,
        z: u32,
        ao: u32,
        face: Face,
        tex_layer: u32,
        u: u32,
        v: u32,
    ) -> Self {
        debug_assert!(
            x <= POS_MASK && y <= POS_MASK && z <= POS_MASK,
            "position out of range"
        );
        debug_assert!(ao <= AO_MASK, "ao out of range");
        debug_assert!(tex_layer <= TEX_LAYER_MASK, "texture layer out of range");
        debug_assert!(u <= EXTENT_MASK && v <= EXTENT_MASK, "u/v out of range");
        let packed0 = x | (y << POS_BITS) | (z << (2 * POS_BITS)) | (ao << (3 * POS_BITS));
        let packed1 = tex_layer | ((face as u32) << FACE_SHIFT) | (u << U_SHIFT) | (v << V_SHIFT);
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
    /// (word 1's spare bit, [`LATENT_BIT`]).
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
        let shade = 1.0 - self.ao() as f32 / 3.0;
        1.0 - shade / (1u32 << self.ao_width_log2()) as f32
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
            packed3: (self.packed3 & !PARENT_BITS)
                | layer
                | (open << PARENT_OPEN_SHIFT)
                | HAS_PARENT_BIT,
            ..self
        }
    }

    /// Returns a copy of this vertex with no parent (the colour morph's part
    /// of word 3 cleared): drawn in its own colours whatever its morph. Its
    /// rise ([`with_rise`](Self::with_rise)) is kept.
    pub fn without_parent(self) -> Self {
        Self {
            packed3: self.packed3 & !PARENT_BITS,
            ..self
        }
    }

    /// Returns a copy of this vertex of a top face carrying how far, in whole
    /// blocks, the face rises when its node is drawn **late** -- nearer the
    /// camera than the distance at which it should already have been
    /// replaced by finer nodes (issue #423, the envelope;
    /// `docs/PHASE3_ARCHITECTURE.md` §9.18): to the highest column under the
    /// face, which no finer level draws ground above. Word 3's bits 21-30.
    /// `mesh.wgsl` never reads it; only the cover pass (`cover.wgsl`) does,
    /// for late nodes. A rise past [`MAX_RISE`] is stored as it (a debug
    /// build refuses it): the generator's columns never stand that far
    /// apart, and a mesh worker must not stop over it.
    pub fn with_rise(self, rise: u32) -> Self {
        debug_assert!(rise <= MAX_RISE, "a rise of {rise} blocks does not fit");
        Self {
            packed3: (self.packed3 & PARENT_BITS) | (rise.min(MAX_RISE) << RISE_SHIFT),
            ..self
        }
    }

    /// The rise [`with_rise`](Self::with_rise) set, in blocks; 0 for a
    /// vertex nobody has called it on.
    pub fn rise(self) -> u32 {
        (self.packed3 >> RISE_SHIFT) & RISE_MASK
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

    /// Returns a copy of this vertex with its second tile coordinate set
    /// (on a wall, the one measured down from the quad's top edge) -- for a
    /// latent riser, whose tile runs over the rows it has at full morph.
    pub fn with_tile_v(self, v: u32) -> Self {
        debug_assert!(v <= EXTENT_MASK, "v out of range");
        Self {
            packed1: (self.packed1 & !(EXTENT_MASK << V_SHIFT)) | (v << V_SHIFT),
            ..self
        }
    }

    /// Returns a copy of this vertex with both tile fields set: for a top
    /// face's corner, the face's extent ([`Mesh::bake_rises`]), from which
    /// the corner's own tile coordinate follows by its corner bits
    /// ([`tile`](Self::tile)).
    pub fn with_tile(self, u: u32, v: u32) -> Self {
        debug_assert!(u <= EXTENT_MASK && v <= EXTENT_MASK, "u/v out of range");
        Self {
            packed1: (self.packed1 & !((EXTENT_MASK << U_SHIFT) | (EXTENT_MASK << V_SHIFT)))
                | (u << U_SHIFT)
                | (v << V_SHIFT),
            ..self
        }
    }

    /// This corner's own tile coordinate, as `mesh.wgsl` draws it: its tile
    /// fields, but on a top face ([`Face::PosY`]) only on the high side of
    /// each axis ([`corner`](Self::corner)) and 0 on the low side -- a top
    /// face's corners may all carry the face's extent ([`Mesh::bake_rises`]).
    pub fn tile(self) -> (u32, u32) {
        if self.face() != Face::PosY {
            return (self.u(), self.v());
        }
        let (u_max, v_max) = self.corner();
        (
            if u_max { self.u() } else { 0 },
            if v_max { self.v() } else { 0 },
        )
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
        (self.packed0 >> (3 * POS_BITS)) & AO_MASK
    }

    pub fn tex_layer(self) -> u32 {
        self.packed1 & TEX_LAYER_MASK
    }

    pub fn face(self) -> Face {
        Face::from_bits((self.packed1 >> FACE_SHIFT) & FACE_MASK)
    }

    pub fn u(self) -> u32 {
        (self.packed1 >> U_SHIFT) & EXTENT_MASK
    }

    pub fn v(self) -> u32 {
        (self.packed1 >> V_SHIFT) & EXTENT_MASK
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
}

/// What a coarse node's top faces rise to when the node is drawn **late**
/// (issue #423; `docs/PHASE3_ARCHITECTURE.md` §9.18): per lattice column,
/// the node-local face row (a block's top, in blocks from the node's floor)
/// of the highest column under it -- the max rule's top for the cell, which
/// no finer level draws ground above, at any morph factor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Envelope {
    /// Lattice columns along x and z (16 for a node).
    pub n: i32,
    /// Blocks per lattice column, along x and z: the node's cell width.
    pub cell: i32,
    /// The envelope's face row per column, at `z * n + x`.
    pub rows: Vec<i32>,
}

impl Envelope {
    /// The envelope's face row over the lattice column `(x, z)`.
    pub fn row(&self, x: i32, z: i32) -> i32 {
        self.rows[(z * self.n + x) as usize]
    }
}

impl Mesh {
    pub fn triangle_count(&self) -> usize {
        self.indices.len() / 3
    }

    /// Bake into every top face ([`Face::PosY`]) how far it rises when its
    /// node is drawn late ([`Vertex::with_rise`]): to the highest envelope
    /// row over the lattice columns it covers, less its own row -- the max
    /// over the cells a merged face spans, so no cell under it is left
    /// short -- and 0 where it already stands as high. And the face's extent
    /// at every corner ([`Vertex::with_tile`]; each corner's own tile
    /// coordinate is drawn from it, [`Vertex::tile`]). A face's four
    /// vertices are its own (the greedy mesher emits four per quad), so the
    /// rise of one face never reaches another. Faces of other directions
    /// are left as they are: the cover pass raises tops and closes their
    /// sides itself (`cover.wgsl`). In a mesh grouped by face
    /// ([`group_by_face`](Self::group_by_face), as the mesher leaves every
    /// mesh) the tops that rise go first in their run, which is all the
    /// cover pass draws ([`rising_tops`](Self::rising_tops)).
    pub fn bake_rises(&mut self, envelope: &Envelope) {
        debug_assert_eq!(self.indices.len() % 6, 0, "a mesh of whole quads");
        let span = |lo: u32, hi: u32| {
            let first = lo as i32 / envelope.cell;
            let last = (hi as i32 + envelope.cell - 1) / envelope.cell;
            first.clamp(0, envelope.n)..last.clamp(0, envelope.n)
        };
        for q in 0..self.indices.len() / 6 {
            let quad = &self.indices[q * 6..q * 6 + 6];
            let first = self.vertices[quad[0] as usize];
            if first.face() != Face::PosY {
                continue;
            }
            let mut corners: Vec<u32> = quad.to_vec();
            corners.sort_unstable();
            corners.dedup();
            let at = |i: &u32| self.vertices[*i as usize];
            let (x0, x1) = corners
                .iter()
                .map(at)
                .fold((u32::MAX, 0), |(a, b), v| (a.min(v.x()), b.max(v.x())));
            let (z0, z1) = corners
                .iter()
                .map(at)
                .fold((u32::MAX, 0), |(a, b), v| (a.min(v.z()), b.max(v.z())));
            let row = first.y() as i32;
            let high = span(z0, z1)
                .flat_map(|z| span(x0, x1).map(move |x| (x, z)))
                .map(|(x, z)| envelope.row(x, z))
                .max()
                .unwrap_or(row);
            let rise = (high - row).max(0) as u32;
            // Every corner carries the face's extent (along z in `u`, along x
            // in `v`, as the mesher tiles a top), so the cover pass can wall
            // the face from any one of them; `mesh.wgsl` draws each corner's
            // own tile coordinate from it by the corner bits (`Vertex::tile`).
            let extent = (z1 - z0, x1 - x0);
            for i in corners {
                let v = &mut self.vertices[i as usize];
                *v = v.with_rise(rise).with_tile(extent.0, extent.1);
            }
        }
        // The tops that rise first in their run, each side in the order it
        // was: the cover pass draws only them ([`rising_tops`](Self::rising_tops)),
        // the main pass the run whole. Its order shows only where two
        // coplanar tops' crack seals overlap (`mesh.wgsl`'s `CRACK_SEAL`, a
        // twentieth of a pixel each side): which of them wins that sliver.
        if let Some((start, end)) = self.top_run() {
            let vertices = &self.vertices;
            let (rising, flat): (Vec<&[u32]>, Vec<&[u32]>) = self.indices[start..end]
                .chunks(6)
                .partition(|q| vertices[q[0] as usize].rise() > 0);
            let ordered: Vec<u32> = rising.into_iter().chain(flat).flatten().copied().collect();
            self.indices[start..end].copy_from_slice(&ordered);
        }
    }

    /// The run of the top faces' indices ([`Face::PosY`]) in a mesh grouped
    /// by face, as `start..end`; `None` for one that is not.
    fn top_run(&self) -> Option<(usize, usize)> {
        if !self.is_grouped_by_face() {
            return None;
        }
        let k = Face::DRAW_ORDER
            .iter()
            .position(|&f| f == Face::PosY)
            .expect("the tops are drawn");
        let start: usize = self.face_indices[..k].iter().map(|&n| n as usize).sum();
        Some((start, start + self.face_indices[k] as usize))
    }

    /// **The top faces that rise when the node is drawn late**, as
    /// `(first_index, index_count)`: the start of the top faces' run, where
    /// [`bake_rises`](Self::bake_rises) puts them -- what the cover pass
    /// draws (issue #423); a count of 0 for a mesh none of whose tops rise,
    /// `None` for a mesh not grouped by face.
    pub fn rising_tops(&self) -> Option<(u32, u32)> {
        let (start, end) = self.top_run()?;
        let rising = self.indices[start..end]
            .chunks(6)
            .take_while(|q| self.vertices[q[0] as usize].rise() > 0)
            .count();
        Some((start as u32, (rising * 6) as u32))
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

    /// Whether `face_indices` accounts for every index.
    pub fn is_grouped_by_face(&self) -> bool {
        self.face_indices.iter().map(|&n| n as usize).sum::<usize>() == self.indices.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vertex_is_sixteen_bytes() {
        assert_eq!(std::mem::size_of::<Vertex>(), 16);
    }

    /// The envelope's rise (issue #423) round-trips in word 3 beside the
    /// colour morph, each leaving the other as it was, and a top face's
    /// corner draws its own tile coordinate from the face's extent.
    #[test]
    fn a_vertex_carries_its_rise_beside_its_parent() {
        let base = Vertex::new(16, 7, 32, 2, Face::PosY, 9, 12, 20)
            .with_corner(true, false)
            .with_morph(1, 1.5);
        for rise in [0, 1, 8, 300, MAX_RISE] {
            let v = base.with_rise(rise).with_parent(4095, 1.0);
            assert_eq!(v.rise(), rise);
            assert_eq!(v.parent(), Some((4095, 1.0)), "the parent keeps the rise");
            let v = v.with_rise(rise / 2).without_parent();
            assert_eq!((v.rise(), v.parent()), (rise / 2, None));
            assert_eq!(
                v.with_parent(3, 0.0).with_rise(rise).parent(),
                Some((3, 0.0))
            );
            assert_eq!((v.morph_level(), v.morph_delta()), (1, 1.5));
        }
        assert_eq!(base.rise(), 0);
        // The face's extent at a corner high along u and low along v.
        let v = base.with_tile(12, 20);
        assert_eq!(v.tile(), (12, 0));
        assert_eq!(v.with_corner(false, true).tile(), (0, 20));
        // A wall's corner is drawn by its fields as they are.
        let wall = Vertex::new(0, 0, 0, 0, Face::PosX, 0, 5, 6).with_corner(false, false);
        assert_eq!(wall.tile(), (5, 6));
    }

    /// The distance morph's bits (issue #380's study) round-trip -- a
    /// negative delta through the arithmetic shift, a too-large one clamped,
    /// the latent flag -- and leave every other field as it was.
    /// Word 3 carries the parent's layer and openness (to 1/255) and
    /// leaves the other three words alone; a vertex without it has none.
    #[test]
    fn a_vertex_carries_its_parent_and_keeps_the_rest() {
        let base = Vertex::new(1023, 7, 512, 2, Face::NegZ, 4095, 255, 200)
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

    /// The openness `mesh.wgsl` lights a vertex by: its AO in thirds, the
    /// shade a `2^width`-th as deep -- 0 for a dark corner of a block, 1 for
    /// an open one, and a dark corner of an 8-wide cell 7/8 open.
    #[test]
    fn openness_is_the_shaders_ao_without_the_floor() {
        let v = |ao, width| Vertex::new(0, 0, 0, ao, Face::PosY, 0, 0, 0).with_ao_width(width);
        assert_eq!(v(0, 0).openness(), 0.0);
        assert_eq!(v(3, 0).openness(), 1.0);
        assert!((v(1, 0).openness() - 1.0 / 3.0).abs() < 1e-6);
        assert_eq!(v(0, 3).openness(), 0.875);
        assert_eq!(v(3, 3).openness(), 1.0);
    }

    #[test]
    fn a_vertex_carries_its_morph_and_keeps_the_rest() {
        let base = Vertex::new(1023, 7, 512, 2, Face::NegZ, 4095, 255, 200)
            .with_corner(true, false)
            .with_ao_width(3)
            .with_node_index(0xBEEF);
        for (level, delta) in [(0, 0.0), (1, -3.25), (2, 17.5), (3, -128.0)] {
            let v = base.with_morph(level, delta).with_latent(level % 2 == 1);
            assert_eq!(v.morph_level(), level);
            assert_eq!(v.morph_delta(), delta.max(-MAX_MORPH_DELTA));
            assert_eq!(v.is_latent(), level % 2 == 1);
            assert_eq!(
                (
                    v.x(),
                    v.y(),
                    v.z(),
                    v.ao(),
                    v.face(),
                    v.tex_layer(),
                    v.u(),
                    v.v()
                ),
                (1023, 7, 512, 2, Face::NegZ, 4095, 255, 200)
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
        assert_eq!(base.with_y(9).z(), 512);
    }

    #[test]
    #[allow(clippy::type_complexity)]
    fn pack_unpack_round_trips_every_field_at_its_limits() {
        let faces = [
            Face::PosX,
            Face::NegX,
            Face::PosY,
            Face::NegY,
            Face::PosZ,
            Face::NegZ,
        ];
        let cases: [(u32, u32, u32, u32, u32, u32, u32, u32); 4] = [
            (0, 0, 0, 0, 0, 0, 0, 0),
            (
                POS_MASK,
                POS_MASK,
                POS_MASK,
                AO_MASK,
                TEX_LAYER_MASK,
                EXTENT_MASK,
                EXTENT_MASK,
                NODE_INDEX_MASK,
            ),
            (17, 512, 999, 2, 4095, 200, 3, 12345),
            (1, 2, 3, 1, 1, 255, 0, 1),
        ];
        for (x, y, z, ao, tex_layer, u, v, node_index) in cases {
            for face in faces {
                let vertex =
                    Vertex::new(x, y, z, ao, face, tex_layer, u, v).with_node_index(node_index);
                assert_eq!(vertex.x(), x, "x for {face:?}");
                assert_eq!(vertex.y(), y, "y for {face:?}");
                assert_eq!(vertex.z(), z, "z for {face:?}");
                assert_eq!(vertex.ao(), ao, "ao for {face:?}");
                assert_eq!(vertex.tex_layer(), tex_layer, "tex_layer for {face:?}");
                assert_eq!(vertex.face(), face, "face round-trip");
                assert_eq!(vertex.u(), u, "u for {face:?}");
                assert_eq!(vertex.v(), v, "v for {face:?}");
                assert_eq!(vertex.node_index(), node_index, "node_index for {face:?}");
            }
        }
    }

    /// The corner bits sit above the node index: setting either keeps the
    /// other, in both orders.
    #[test]
    fn corner_and_node_index_keep_each_other() {
        let v = Vertex::new(1, 2, 3, 1, Face::PosZ, 7, 4, 5);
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
        let v = Vertex::new(1, 2, 3, 1, Face::PosZ, 7, 4, 5);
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
        let x_only = Vertex::new(POS_MASK, 0, 0, 0, Face::PosX, 0, 0, 0);
        assert_eq!((x_only.y(), x_only.z(), x_only.ao()), (0, 0, 0));

        let y_only = Vertex::new(0, POS_MASK, 0, 0, Face::PosX, 0, 0, 0);
        assert_eq!((y_only.x(), y_only.z(), y_only.ao()), (0, 0, 0));

        let z_only = Vertex::new(0, 0, POS_MASK, 0, Face::PosX, 0, 0, 0);
        assert_eq!((z_only.x(), z_only.y(), z_only.ao()), (0, 0, 0));

        let ao_only = Vertex::new(0, 0, 0, AO_MASK, Face::PosX, 0, 0, 0);
        assert_eq!((ao_only.x(), ao_only.y(), ao_only.z()), (0, 0, 0));

        let tex_only = Vertex::new(0, 0, 0, 0, Face::PosX, TEX_LAYER_MASK, 0, 0);
        assert_eq!(tex_only.face(), Face::PosX);
        assert_eq!((tex_only.u(), tex_only.v()), (0, 0));

        let u_only = Vertex::new(0, 0, 0, 0, Face::PosX, 0, EXTENT_MASK, 0);
        assert_eq!((u_only.tex_layer(), u_only.v()), (0, 0));

        let v_only = Vertex::new(0, 0, 0, 0, Face::PosX, 0, 0, EXTENT_MASK);
        assert_eq!((v_only.tex_layer(), v_only.u()), (0, 0));

        let node_index_only =
            Vertex::new(0, 0, 0, 0, Face::PosX, 0, 0, 0).with_node_index(NODE_INDEX_MASK);
        assert_eq!(
            (
                node_index_only.x(),
                node_index_only.y(),
                node_index_only.z(),
                node_index_only.ao(),
                node_index_only.tex_layer(),
                node_index_only.u(),
                node_index_only.v(),
            ),
            (0, 0, 0, 0, 0, 0, 0)
        );
        assert_eq!(node_index_only.face(), Face::PosX);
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
}
