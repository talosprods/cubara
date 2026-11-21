//! The far terrain's GPU half (`docs/PROPOSAL_FAR_VIEW.md` §3.2): where the
//! patches' quads live on the GPU, which of them are drawn this frame, and
//! the parameters `far.wgsl` reads.
//!
//! Which patches exist and what faces they are made of is decided elsewhere
//! (`cubara_world::far`), and handed over as plain numbers -- this crate does
//! not depend on the world crate (Rule 3), so a patch arrives as a
//! [`FarPatch`] and leaves as a [`FarSlot`].
//!
//! A patch is drawn from **shared corners** (issue #422,
//! `docs/PHASE3_ARCHITECTURE.md` §9.9): four vertices a quad, the corners of
//! its top ([`dense_patch`]), and an index list of its own that draws the
//! tops and stands every wall between corners that are already there
//! ([`patch_indices`]). The faces the mesher made stay the description of
//! what a patch looks like ([`FarFace`]); a test holds the triangles to them.

use crate::aggregate::Materials;
use crate::anchor::{self, Anchor};
use crate::arena::SlabAllocator;
use crate::culling::{Aabb, Frustum};
use crate::render::far_bind_group_layout;
use glam::Vec3;

/// Quads along one side of a patch. Must match `far.wgsl`'s `QUADS` and
/// `cubara_world::far::PATCH_QUADS`; the app asserts the second.
pub const FAR_QUADS: usize = 32;

/// Which way a [`FarFace`] looks. `far.wgsl`'s `DIR_*` and `FACE_NORMALS`
/// are in this order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FarDir {
    Top = 0,
    PosX = 1,
    NegX = 2,
    PosZ = 3,
    NegZ = 4,
}

impl FarDir {
    pub const ALL: [FarDir; 5] = [
        FarDir::Top,
        FarDir::PosX,
        FarDir::NegX,
        FarDir::PosZ,
        FarDir::NegZ,
    ];

    /// The unit vector a face of this direction looks along.
    pub fn normal(self) -> Vec3 {
        match self {
            FarDir::Top => Vec3::Y,
            FarDir::PosX => Vec3::X,
            FarDir::NegX => Vec3::NEG_X,
            FarDir::PosZ => Vec3::Z,
            FarDir::NegZ => Vec3::NEG_Z,
        }
    }

    /// Whether this is a wall standing on a line of constant x.
    fn faces_x(self) -> bool {
        matches!(self, FarDir::PosX | FarDir::NegX)
    }

    /// The way a wall on the same line faces from its other side. A top has
    /// none: itself.
    pub fn opposite(self) -> FarDir {
        match self {
            FarDir::Top => FarDir::Top,
            FarDir::PosX => FarDir::NegX,
            FarDir::NegX => FarDir::PosX,
            FarDir::PosZ => FarDir::NegZ,
            FarDir::NegZ => FarDir::PosZ,
        }
    }
}

/// One rectangle of a patch drawn as blocks -- a flat top or a wall
/// (`cubara_world::far::Face`, which this mirrors field for field because
/// this crate does not depend on that one, Rule 3).
///
/// In quads from the patch's low corner. A top spans `i0..i1` by `j0..j1` at
/// height `top`; a wall stands on one quad line (`i0 == i1` facing along x,
/// `j0 == j1` facing along z), runs along the other axis, and hangs from
/// `top` down `rise` blocks -- and, on the patch's edge (`border`), the
/// patch's skirt below that.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FarFace {
    pub dir: FarDir,
    pub i0: u8,
    pub j0: u8,
    pub i1: u8,
    pub j1: u8,
    /// The height of a top, or of a wall's upper edge, in whole blocks.
    pub top: i32,
    /// A wall: the blocks of step it shows. Zero for a top.
    pub rise: u32,
    pub border: bool,
    /// The share of the face, in 255ths, that is the surface block (its side
    /// on a wall, its top on a top) and that is soil; the rest is stone. A
    /// top is all surface block, but where it shows a pit's floor.
    pub mix: [u8; 2],
    /// How open the face is to the sky, in 255ths: what ambient occlusion
    /// leaves of its light ([`face_open`]).
    pub open: u8,
}

/// One corner of a [`FarFace`]: where the face says it is. The triangles a
/// patch is drawn with are held to these (`tests::
/// the_shared_corners_draw_the_faces_the_mesher_makes`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FarVertex {
    /// The corner's place on the patch's grid of quad corners, `0..=32`.
    pub at: [i32; 2],
    pub dir: FarDir,
    /// Which corner of its face: bit 0, the high end of the face's ground
    /// axis (x for a top and for a wall facing along z, z for a wall facing
    /// along x); bit 1, the high end of the other (z for a top, **up** for a
    /// wall, so a wall's lower corners are the ones without it).
    pub corner: u8,
    pub top: i32,
    pub rise: u32,
    pub border: bool,
}

/// The heights a face can carry: 18 bits, biased.
pub const FAR_TOP_RANGE: std::ops::RangeInclusive<i32> = -131_072..=131_071;
/// The tallest step a face can carry: 14 bits.
pub const FAR_MAX_RISE: u32 = 16_383;

impl FarVertex {
    /// The corner's height, in blocks, in a patch whose skirt is `skirt`
    /// deep: the face's top, but for a wall's lower corners.
    pub fn y(&self, skirt: f32) -> f32 {
        let low = self.dir != FarDir::Top && self.corner & 2 == 0;
        let drop = if low {
            self.rise as f32 + if self.border { skirt } else { 0.0 }
        } else {
            0.0
        };
        self.top as f32 - drop
    }
}

impl FarFace {
    /// The face's four corners, in the order that draws it: with
    /// [`QUAD_INDICES`], two triangles wound counter-clockwise as seen from
    /// the side the face looks out of (the far pipeline culls the back).
    pub fn corners(&self) -> [FarVertex; 4] {
        let v = |at: [u8; 2], corner: u8| FarVertex {
            at: [at[0] as i32, at[1] as i32],
            dir: self.dir,
            corner,
            top: self.top,
            rise: self.rise,
            border: self.border,
        };
        let (i0, j0, i1, j1) = (self.i0, self.j0, self.i1, self.j1);
        match self.dir {
            FarDir::Top => [
                v([i0, j0], 0),
                v([i1, j0], 1),
                v([i0, j1], 2),
                v([i1, j1], 3),
            ],
            // A wall: low end and high end of its run, bottom then top --
            // and the other way along the run for the two directions that
            // would otherwise wind clockwise.
            FarDir::PosX => [
                v([i0, j0], 0),
                v([i0, j1], 1),
                v([i0, j0], 2),
                v([i0, j1], 3),
            ],
            FarDir::NegX => [
                v([i0, j1], 1),
                v([i0, j0], 0),
                v([i0, j1], 3),
                v([i0, j0], 2),
            ],
            FarDir::PosZ => [
                v([i1, j0], 1),
                v([i0, j0], 0),
                v([i1, j0], 3),
                v([i0, j0], 2),
            ],
            FarDir::NegZ => [
                v([i0, j0], 0),
                v([i1, j0], 1),
                v([i0, j0], 2),
                v([i1, j0], 3),
            ],
        }
    }
}

/// The indices that draw a face from its four [`corners`](FarFace::corners).
pub const QUAD_INDICES: [u16; 6] = [0, 2, 1, 1, 2, 3];

/// **The one place a face's colour is decided** (the seam issue #422 asks
/// for; `far.wgsl`'s `face_colour` is this, and a golden test holds the two
/// together): the mix of the surface block, soil and stone the face carries
/// -- the surface block's side on a wall, its top on a top. A wall's mix is
/// what level 0's own risers facing that way are made of over the wall's
/// quad (`cubara_world::far::QuadGround`, issue #423 decision 2), not what
/// the wall's height would suggest; a top's is the surface block, or the
/// floor of a pit level 0 shows from above there (`WorldGen::top_layer`).
pub fn face_colour(materials: &Materials, face: &FarFace) -> Vec3 {
    let shown = if face.dir == FarDir::Top {
        materials.top
    } else {
        materials.side
    };
    let surface = face.mix[0] as f32 / 255.0;
    let soil = face.mix[1] as f32 / 255.0;
    shown * surface + materials.soil * soil + materials.stone * (1.0 - surface - soil)
}

/// How much of its light a face keeps: `mesh.wgsl`'s ambient occlusion for
/// a face as open to the sky as level 0's faces over the same ground are on
/// average (`FarFace::open`), `ao_floor + (1 - ao_floor) * open`. The far
/// terrain's twin of `aggregate::ao_fraction` at a width of one block, with
/// the mean of the corners' levels in place of one corner's.
pub fn face_open(face: &FarFace, ao_floor: f32) -> f32 {
    ao_floor + (1.0 - ao_floor) * (face.open as f32 / 255.0)
}

/// One patch, as the renderer needs it: where it is, how coarse, and its
/// faces.
#[derive(Clone, Copy, Debug)]
pub struct FarPatch<'a> {
    /// The lowest `(x, z)` corner, in blocks -- the integer it is
    /// (`cubara_world::far::PatchKey::origin`), so the render anchor is
    /// subtracted from it exactly (issue #379).
    pub origin: [i64; 2],
    /// The width of one quad, in blocks.
    pub quad: f32,
    pub faces: &'a [FarFace],
    /// How far the walls on the patch's edge hang below the step they show,
    /// in blocks: deep enough to cover the gap to a neighbour of another
    /// level.
    pub skirt: f32,
}

/// Where a patch was put, to remove it by later.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FarSlot(u32);

/// What `far.wgsl` reads besides the vertices.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FarParams {
    /// The box the voxel rings draw themselves, `(min, max)` in blocks --
    /// integers (chunk edges), subtracted from exactly like a tile origin.
    /// Nothing of the far terrain is drawn inside it. `None`: no hole.
    pub hole: Option<([i32; 3], [i32; 3])>,
    /// What the ground is made of: the mean colours of its faces
    /// ([`crate::materials::mean_color`]) and the soil's depth, for
    /// [`face_colour`].
    pub materials: Materials,
}

/// What the ground is made of, from the block textures: each face's texture
/// averaged ([`crate::materials::mean_color`]), falling back to plain
/// colours where a texture is missing, with the world's `soil_depth`
/// (`cubara_world::SOIL_DEPTH`, which this crate cannot name).
pub fn ground_materials(soil_depth: f32) -> Materials {
    let mean = |name: &str, fallback: Vec3| {
        crate::materials::mean_color(name).map_or(fallback, Vec3::from)
    };
    let p = PLACEHOLDER_MATERIALS;
    Materials {
        top: mean("grass_top", p.top),
        side: mean("grass_side", p.side),
        soil: mean("soil", p.soil),
        stone: mean("stone", p.stone),
        soil_depth,
    }
}

/// Plain grass-and-dirt colours, for before the real ones are set.
const PLACEHOLDER_MATERIALS: Materials = Materials {
    top: Vec3::new(0.2, 0.4, 0.15),
    side: Vec3::new(0.3, 0.3, 0.15),
    soil: Vec3::new(0.3, 0.2, 0.1),
    stone: Vec3::new(0.4, 0.4, 0.4),
    soil_depth: 3.0,
};

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct PatchGpu {
    origin: [f32; 2],
    quad: f32,
    skirt: f32,
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct ParamsGpu {
    /// `w`: the height hidden vertices go to ([`hidden_height`]).
    hole_min: [f32; 4],
    hole_max: [f32; 4],
    top_color: [f32; 4],
    /// `w`: the soil's depth, in blocks.
    side_color: [f32; 4],
    soil_color: [f32; 4],
    stone_color: [f32; 4],
}

impl ParamsGpu {
    /// `p` with its hole made relative to `anchor` -- the space `far.wgsl`'s
    /// vertices are in.
    fn new(p: FarParams, anchor: Anchor, raised: bool) -> Self {
        // No hole: an empty box, min above max, which nothing is inside.
        let (min, max) = match p.hole {
            Some((min, max)) => (anchor::offset(min, anchor), anchor::offset(max, anchor)),
            None => (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)),
        };
        let m = p.materials;
        Self {
            // The two heights `hidden_height` chooses between.
            hole_min: [
                min.x,
                min.y,
                min.z,
                if raised { max.y + 1.0 } else { min.y - 1.0 },
            ],
            hole_max: [max.x, max.y, max.z, 0.0],
            top_color: m.top.extend(1.0).to_array(),
            side_color: m.side.extend(m.soil_depth).to_array(),
            soil_color: m.soil.extend(1.0).to_array(),
            stone_color: m.stone.extend(1.0).to_array(),
        }
    }
}

// ---------------------------------------------------------------------------
// The patch as the GPU holds it: shared corners (issue #422,
// `docs/PHASE3_ARCHITECTURE.md` §9.9).
// ---------------------------------------------------------------------------

/// Quads in a patch.
pub const FAR_CELLS: usize = FAR_QUADS * FAR_QUADS;

/// The vertices of a patch's quads: four a quad, the corners of its top, at
/// its height. **Every face of the patch is drawn from these**: a top is its
/// quad's four, and the riser between two neighbouring quads is the two
/// corners each has on the line between them -- so a riser needs no vertices
/// of its own.
///
/// Why this and not four vertices a face: the far pass is bound by the
/// vertices the GPU shades, about 0.4 ns each whatever the shader does
/// (`docs/PHASE3_ARCHITECTURE.md` §9.8). As separate faces a quad cost about
/// nine and a half of them (four a face, two facing faces, padding to the
/// draw's size class); as shared corners it costs four.
pub const FAR_CELL_VERTICES: usize = FAR_CELLS * 4;

/// Corners of the patch's grid along one of its edges.
pub const FAR_EDGE_CORNERS: usize = FAR_QUADS + 1;

/// The vertices under a patch's own edges, where its walls hang a skirt
/// below the step they show and so have no quad to borrow a corner from: one
/// under every grid corner along each of the four edges, shared by the two
/// walls that meet there.
pub const FAR_EDGE_VERTICES: usize = 4 * FAR_EDGE_CORNERS;

/// Everything a patch draws from: [`FAR_CELL_VERTICES`] then
/// [`FAR_EDGE_VERTICES`]. Fits an index of 16 bits.
pub const FAR_PATCH_VERTICES: usize = FAR_CELL_VERTICES + FAR_EDGE_VERTICES;

/// Words one quad takes in the cells buffer: its top's height and how open
/// it is; what the top wears; then one word for each of its four sides
/// ([`CORNER_SIDES`]) -- the wall that stands there, whichever of the two
/// quads it belongs to: the share of it that is the surface block, the
/// share that is soil, how open it is, and which way it faces.
pub const FAR_CELL_WORDS: usize = 6;

/// Where in a slot the edge vertices' heights start, in words.
const EDGE_AT: usize = FAR_CELLS * FAR_CELL_WORDS;

/// Words one patch takes in the cells buffer.
pub const FAR_SLOT_WORDS: usize = EDGE_AT + FAR_EDGE_VERTICES;

/// How near the height of its triangle's first corner a pixel must be for
/// `far.wgsl` to take it for a top's: this many blocks, or [`TOP_EPS_OF`] of
/// that height where that is more. A top is at that height all over; a
/// wall, a whole number of blocks tall, only along its own edge -- a strip
/// this wide, which then shows the top beside it.
///
/// **Chosen, not derived.** It has to be more than an interpolated height
/// can be out by, and no more than can be helped: a strip of 1/32 block
/// was tried first and took 2.2% of the far terrain's riser pixels for
/// tops (one-block risers, a pixel tall, are most of them). Interpolating
/// three equal heights is exact on hardware that steps a plane equation and
/// out by a few units in the last place on hardware that weighs the corners
/// -- about `height * 2^-21` -- so the strip is 1/256 block near the anchor's
/// own height, where the land is, and grows to 1/64 at the 4,096 blocks an
/// anchor can leave.
pub const TOP_EPS: f32 = 1.0 / 256.0;

/// [`TOP_EPS`]'s share of the height itself: `2^-18`.
pub const TOP_EPS_OF: f32 = 1.0 / 262_144.0;

/// The bit an edge vertex's word carries when a wall hangs from it.
const EDGE_HANGS: u32 = 1 << 31;

/// **Which side of its quad each corner speaks for**: the wall on that side
/// reads its colour from this corner (`far.wgsl`'s flat `wall`), whichever
/// of the two quads beside it is the higher. Corner `k` is the high end of x
/// when its bit 0 is set and of z when its bit 1 is.
///
/// A wall has two corners that speak for it, one of each quad, at opposite
/// ends of its run and -- since one quad is its top and the other its foot
/// -- at opposite heights: the two points its triangles fan out from
/// ([`patch_indices`]). A quad has four sides and four corners, so no corner
/// speaks for two walls, and a top needs none: every corner knows its own
/// quad's top.
pub const CORNER_SIDES: [FarDir; 4] = [FarDir::NegZ, FarDir::PosX, FarDir::NegX, FarDir::PosZ];

/// The edges of a patch, in the order of the edge vertices and of the
/// shader's `edge`: the wall on it faces `-x`, `+x`, `-z`, `+z`.
pub const EDGE_DIRS: [FarDir; 4] = [FarDir::NegX, FarDir::PosX, FarDir::NegZ, FarDir::PosZ];

/// Which word of a quad holds the wall on its `dir` side: the index of the
/// corner that speaks for it ([`CORNER_SIDES`]).
fn side_of(dir: FarDir) -> usize {
    CORNER_SIDES
        .iter()
        .position(|&d| d == dir)
        .expect("a wall's direction")
}

/// **A patch as the GPU holds it**, from the faces the mesher made
/// (`cubara_world::far::mesh`): [`FAR_SLOT_WORDS`] words.
///
/// The faces say what the patch looks like; what the GPU draws is its quads.
/// Per quad this keeps the height of its top, what the top wears and how
/// open it is, and for each of its four sides the wall that stands there --
/// written to both quads the wall stands between, so that a corner of
/// either can speak for it ([`CORNER_SIDES`]). Per corner along the patch's
/// edges it keeps how low the walls that meet there hang: the lower of the
/// two, so they share the vertex. The risers between neighbouring quads
/// follow from the heights ([`patch_indices`]).
///
/// Panics if a quad has no top, or a wall belongs to no quad: the mesher
/// gives every quad a top and stands every wall on one.
pub fn dense_patch(faces: &[FarFace]) -> Vec<u32> {
    let n = FAR_QUADS as i32;
    let mut words = vec![0u32; FAR_SLOT_WORDS];
    let mut covered = [false; FAR_CELLS];
    // Under each quad along each edge: the foot of its edge wall, less the
    // skirt.
    let mut foot = [[None::<i32>; FAR_QUADS]; 4];
    let cell_at = |i: usize, j: usize| (j * FAR_QUADS + i) * FAR_CELL_WORDS;
    let inside = |(i, j): (i32, i32)| (0..n).contains(&i) && (0..n).contains(&j);
    let biased =
        |h: i32| (h.clamp(*FAR_TOP_RANGE.start(), *FAR_TOP_RANGE.end()) - FAR_TOP_RANGE.start()) as u32;
    for face in faces {
        let (i0, j0, i1, j1) = (
            face.i0 as usize,
            face.j0 as usize,
            face.i1 as usize,
            face.j1 as usize,
        );
        if face.dir == FarDir::Top {
            for j in j0..j1 {
                for i in i0..i1 {
                    covered[j * FAR_QUADS + i] = true;
                    let w = cell_at(i, j);
                    words[w] = biased(face.top) | (face.open as u32) << 18;
                    words[w + 1] = face.mix[0] as u32 | (face.mix[1] as u32) << 8;
                }
            }
            continue;
        }
        let side = face.mix[0] as u32
            | (face.mix[1] as u32) << 8
            | (face.open as u32) << 16
            | (face.dir as u32) << 24;
        let (line, along) = if face.dir.faces_x() {
            (i0 as i32, j0..j1)
        } else {
            (j0 as i32, i0..i1)
        };
        for k in along {
            let at = k as i32;
            // The quad the wall belongs to -- the higher of the two it
            // stands between, or the one inside the patch's edge -- and the
            // one it looks out over.
            let (own, other) = match face.dir {
                FarDir::PosX => ((line - 1, at), (line, at)),
                FarDir::NegX => ((line, at), (line - 1, at)),
                FarDir::PosZ => ((at, line - 1), (at, line)),
                _ => ((at, line), (at, line - 1)),
            };
            assert!(inside(own), "a wall that belongs to no quad: {face:?}");
            words[cell_at(own.0 as usize, own.1 as usize) + 2 + side_of(face.dir)] = side;
            if inside(other) {
                let w = cell_at(other.0 as usize, other.1 as usize);
                words[w + 2 + side_of(face.dir.opposite())] = side;
            } else {
                // On the patch's edge: it hangs its step, and a skirt.
                let edge = EDGE_DIRS
                    .iter()
                    .position(|&d| d == face.dir)
                    .expect("a wall");
                let rise = face.rise.min(FAR_MAX_RISE) as i32;
                foot[edge][k] = Some(face.top - rise);
            }
        }
    }
    assert!(
        covered.iter().all(|&c| c),
        "a patch's quads are all under a top"
    );
    for (edge, feet) in foot.iter().enumerate() {
        for k in 0..FAR_EDGE_CORNERS {
            // The lower of the two walls that meet under this corner.
            let low = [k.checked_sub(1), (k < FAR_QUADS).then_some(k)]
                .into_iter()
                .flatten()
                .filter_map(|quad| feet[quad])
                .min();
            if let Some(low) = low {
                words[EDGE_AT + edge * FAR_EDGE_CORNERS + k] = biased(low) | EDGE_HANGS;
            }
        }
    }
    words
}

/// A quad's height in a patch's [`dense_patch`] words.
pub fn cell_height(words: &[u32], cell: usize) -> i32 {
    (words[cell * FAR_CELL_WORDS] & 0x3_FFFF) as i32 + FAR_TOP_RANGE.start()
}

/// The wall on side `side` ([`CORNER_SIDES`]) of quad `cell` in a patch's
/// [`dense_patch`] words: `(mix, open, the way it faces)`. `None`: no wall
/// stands there.
pub fn cell_wall(words: &[u32], cell: usize, side: usize) -> Option<([u8; 2], u8, FarDir)> {
    let word = words[cell * FAR_CELL_WORDS + 2 + side];
    let dir = FarDir::ALL[((word >> 24) & 0x7) as usize];
    (dir != FarDir::Top).then_some((
        [(word & 0xFF) as u8, ((word >> 8) & 0xFF) as u8],
        ((word >> 16) & 0xFF) as u8,
        dir,
    ))
}

/// Which corner of the patch's grid a vertex is, and whose, as `far.wgsl`'s
/// `vs_main` works it out from the vertex index: the first
/// [`FAR_CELL_VERTICES`] are the corners of the quads, then one under every
/// grid corner along each edge ([`EDGE_DIRS`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PatchVertex {
    /// The place on the patch's grid of quad corners, `0..=32`.
    pub at: [i32; 2],
    /// The quad it belongs to, `FAR_QUADS * j + i`: a quad's own corner, or
    /// for an edge vertex the quad whose edge wall it speaks for.
    pub cell: usize,
    /// Which corner of that quad's footprint it is at or under.
    pub corner: u8,
    /// The side of that quad whose wall it speaks for ([`CORNER_SIDES`]).
    pub side: usize,
    /// An edge vertex: the edge ([`EDGE_DIRS`]'s order) it hangs under, and
    /// the grid corner along it.
    pub edge: Option<(usize, usize)>,
}

impl PatchVertex {
    pub fn of(vertex: usize) -> Self {
        let q = FAR_QUADS;
        if vertex < FAR_CELL_VERTICES {
            let (cell, corner) = (vertex / 4, vertex % 4);
            return Self {
                at: [
                    (cell % q + (corner & 1)) as i32,
                    (cell / q + (corner >> 1)) as i32,
                ],
                cell,
                corner: corner as u8,
                side: corner,
                edge: None,
            };
        }
        let n = vertex - FAR_CELL_VERTICES;
        let (edge, k) = (n / FAR_EDGE_CORNERS, n % FAR_EDGE_CORNERS);
        // The quad before this corner along the edge, and the one after.
        let (before, after) = (k.max(1) - 1, k.min(q - 1));
        // The quad whose wall the vertex speaks for is the one whose other
        // speaking corner is at the wall's far end ([`patch_indices`]).
        let (ci, cj, at, side) = match edge {
            0 => (0, after, [0, k], 2),
            1 => (q - 1, before, [q, k], 1),
            2 => (before, 0, [k, 0], 0),
            _ => (after, q - 1, [k, q], 3),
        };
        Self {
            at: [at[0] as i32, at[1] as i32],
            cell: cj * q + ci,
            corner: ((at[0] - ci) | (at[1] - cj) << 1) as u8,
            side,
            edge: Some((edge, k)),
        }
    }
}

/// **What a patch's triangles depend on**: the height of every one of its
/// vertices. Kept for every held patch, so that its triangles can be made
/// again for another eye ([`patch_indices`]).
#[derive(Clone, Debug, PartialEq)]
pub struct PatchShape {
    /// Every quad's top, in blocks, row by row.
    tops: Vec<i32>,
    /// Every edge vertex's height, skirt included, in the order of the
    /// vertices; NaN where no wall hangs.
    feet: Vec<f32>,
}

impl PatchShape {
    /// The shape of a patch of [`dense_patch`] `words` whose skirt is
    /// `skirt` deep.
    pub fn of(words: &[u32], skirt: f32) -> Self {
        Self {
            tops: (0..FAR_CELLS).map(|c| cell_height(words, c)).collect(),
            feet: words[EDGE_AT..]
                .iter()
                .map(|&word| {
                    if word & EDGE_HANGS == 0 {
                        return f32::NAN;
                    }
                    ((word & 0x3_FFFF) as i32 + FAR_TOP_RANGE.start()) as f32 - skirt
                })
                .collect(),
        }
    }

    /// The top of quad `(i, j)`.
    pub fn top(&self, i: usize, j: usize) -> i32 {
        self.tops[j * FAR_QUADS + i]
    }

    /// The height of vertex `v` ([`PatchVertex`]), in blocks: its quad's
    /// top, or for an edge vertex the foot of the walls that hang there. NaN
    /// for an edge vertex no wall hangs from, which nothing draws.
    pub fn y(&self, v: usize) -> f32 {
        if v < FAR_CELL_VERTICES {
            self.tops[v / 4] as f32
        } else {
            self.feet[v - FAR_CELL_VERTICES]
        }
    }

    /// Whether a wall hangs on `edge` beside its quad `k`.
    fn edge_wall(&self, edge: usize, k: usize) -> bool {
        let at = edge * FAR_EDGE_CORNERS + k;
        !self.feet[at].is_nan() && !self.feet[at + 1].is_nan()
    }

    /// The lowest and highest point of the patch: the foot of its deepest
    /// wall, skirt included, and its highest top.
    pub fn min_max(&self) -> (f32, f32) {
        let tops = self.tops.iter().map(|&t| t as f32);
        let feet = self.feet.iter().copied().filter(|f| !f.is_nan());
        tops.chain(feet)
            .fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), y| {
                (lo.min(y), hi.max(y))
            })
    }

    /// The vertices standing on the grid corner `at`: a corner of each quad
    /// around it, and the edge vertices under it.
    fn column(&self, at: [usize; 2]) -> ([u16; 6], usize) {
        let q = FAR_QUADS;
        let [gi, gj] = at;
        let mut out = ([0u16; 6], 0);
        let mut push = |v: usize| {
            out.0[out.1] = v as u16;
            out.1 += 1;
        };
        // The quad on each side of the corner, and its corner there.
        for (di, dj, corner) in [(1, 1, 3), (0, 1, 2), (1, 0, 1), (0, 0, 0)] {
            if gi >= di && gj >= dj && gi - di < q && gj - dj < q {
                push(((gj - dj) * q + (gi - di)) * 4 + corner);
            }
        }
        for (edge, on, k) in [(0, gi == 0, gj), (1, gi == q, gj), (2, gj == 0, gi), (3, gj == q, gi)]
        {
            let v = FAR_CELL_VERTICES + edge * FAR_EDGE_CORNERS + k;
            if on && !self.y(v).is_nan() {
                push(v);
            }
        }
        out
    }

    /// The vertices on the grid corner `at` strictly between the heights of
    /// `from` and `to`, in the order met going from the one to the other,
    /// one for each height: **where the edge of a wall from `from` to `to`
    /// must be cut**, because another face ends on it there.
    fn between(&self, at: [usize; 2], from: u16, to: u16) -> ([u16; 6], usize) {
        let (from, to) = (self.y(from as usize), self.y(to as usize));
        let (lo, hi) = (from.min(to), from.max(to));
        let (column, n) = self.column(at);
        let mut out = ([0u16; 6], 0);
        for &v in &column[..n] {
            let y = self.y(v as usize);
            let known = out.0[..out.1].iter().any(|&o| self.y(o as usize) == y);
            if y > lo && y < hi && !known {
                out.0[out.1] = v;
                out.1 += 1;
            }
        }
        let down = from > to;
        out.0[..out.1].sort_by(|&a, &b| {
            let order = self.y(a as usize).total_cmp(&self.y(b as usize));
            if down {
                order.reverse()
            } else {
                order
            }
        });
        out
    }
}

/// Which of the four wall directions (`PosX`, `NegX`, `PosZ`, `NegZ`, as
/// [`FarDir`] orders them) an eye at `eye` can see the front of, for a patch
/// whose box is `b` (both relative to the same anchor): a wall facing `+x`
/// stands somewhere in the box's span of x and is seen only from further
/// along `+x` than itself, so not at all from an eye at or before the box's
/// low side -- and so on for the other three.
///
/// What the voxel arena does per node (`arena::faces_facing`), and for the
/// same reason: about two walls in five face away from any one eye, and a
/// triangle that is not sent is cheaper than one the GPU culls.
pub fn walls_facing(b: &Aabb, eye: Vec3) -> [bool; 4] {
    [
        eye.x > b.min.x,
        eye.x < b.max.x,
        eye.z > b.min.z,
        eye.z < b.max.z,
    ]
}

/// Rows of quads walked together by [`patch_indices`]. **Chosen, not
/// derived**: the GPU shades a vertex again unless it shaded it a few dozen
/// vertices ago, so the quads are visited in bands narrow enough that the
/// corners a riser borrows from the next row are still warm when that row's
/// top comes. Measured on the M3 with the shared corners' first form: any
/// band from one row to eight is as fast, and a whole patch's width is not
/// (`docs/PHASE3_ARCHITECTURE.md` §9.9).
const BAND: usize = 4;

/// A wall's four corners, as vertices: the top and the foot of it at the low
/// and at the high end of its run -- and which of the two corners at the low
/// end speaks for it ([`CORNER_SIDES`]); at the high end it is the other.
struct WallEnds {
    top_lo: u16,
    top_hi: u16,
    foot_lo: u16,
    foot_hi: u16,
    lo_speaks_at_top: bool,
}

/// **The triangles of a patch**, as indices of its vertices
/// ([`PatchVertex`]): the tops, the risers between neighbouring quads, and
/// the walls on its edge -- of the walls, those facing a way `facing` holds
/// (`PosX`, `NegX`, `PosZ`, `NegZ`).
///
/// - A top: [`QUAD_INDICES`] over its quad's four corners.
/// - A riser: between the two corners the higher quad has on the line and
///   the two the lower has. **It is cut wherever another face ends on its
///   edge**: at a grid corner four quads meet, each at its own height, and
///   the riser's upright edge there passes the corners of the two quads it
///   does not stand between ([`PatchShape::between`]). A rectangle from
///   corner to corner would leave those corners in the middle of its edge --
///   a T-junction, which a rasteriser fills from each side by its own
///   rounding and so leaves a pixel open now and then: the holes the first
///   shared corners showed (22 to 27 frames of 1,200 on the flight eye).
///   So a riser is two fans. One starts at the corner that speaks for it at
///   the low end of its run and takes every vertex on the upright edge at
///   the high end; the other starts at the corner that speaks for it at the
///   high end and takes the edge at the low end. Every edge in the patch is
///   then an edge of every face that touches it, end to end.
/// - A wall on the patch's edge: the same, between its quad's two corners
///   on the edge and the two edge vertices under them.
///
/// **Every triangle of a wall starts at a corner that speaks for it**
/// ([`CORNER_SIDES`]), which is where `far.wgsl` reads the wall's colour
/// (a flat varying: the first vertex's). A top needs no such corner: all of
/// its corners carry its colour.
///
/// **`hidden`**, when given, says of every vertex whether the join with the
/// voxels' box sends it out of sight ([`hidden_vertices`]): a triangle with
/// such a corner is left out. That is for an eye inside the box
/// ([`FarTerrain::prepare`]), where those triangles are sheets from the
/// ground up to above the box that only ever show the eye their back -- as
/// long as each stands between a quad's own four corners. A cut riser does
/// not: it borrows the corners of the quads beside it, which the join may
/// treat otherwise, and a sheet between a folded corner and a hidden one of
/// another quad can face anywhere.
///
/// The quads are visited in bands of [`BAND`] rows.
pub fn patch_indices(
    shape: &PatchShape,
    facing: [bool; 4],
    hidden: Option<&[bool]>,
    out: &mut Vec<u16>,
) {
    let q = FAR_QUADS;
    let start = out.len();
    let v = |i: usize, j: usize, k: usize| ((j * q + i) * 4 + k) as u16;
    let e = |edge: usize, k: usize| (FAR_CELL_VERTICES + edge * FAR_EDGE_CORNERS + k) as u16;
    let faces = |dir: FarDir| facing[dir as usize - 1];
    for band in (0..q).step_by(BAND) {
        for i in 0..q {
            for j in band..(band + BAND).min(q) {
                out.extend(QUAD_INDICES.map(|k| v(i, j, k as usize)));
                // The walls on the patch's edge beside this quad.
                if i == 0 && shape.edge_wall(0, j) && faces(FarDir::NegX) {
                    let ends = WallEnds {
                        top_lo: v(i, j, 0),
                        top_hi: v(i, j, 2),
                        foot_lo: e(0, j),
                        foot_hi: e(0, j + 1),
                        lo_speaks_at_top: false,
                    };
                    wall(shape, out, FarDir::NegX, [0, j], [0, j + 1], ends);
                }
                if i == q - 1 && shape.edge_wall(1, j) && faces(FarDir::PosX) {
                    let ends = WallEnds {
                        top_lo: v(i, j, 1),
                        top_hi: v(i, j, 3),
                        foot_lo: e(1, j),
                        foot_hi: e(1, j + 1),
                        lo_speaks_at_top: true,
                    };
                    wall(shape, out, FarDir::PosX, [q, j], [q, j + 1], ends);
                }
                if j == 0 && shape.edge_wall(2, i) && faces(FarDir::NegZ) {
                    let ends = WallEnds {
                        top_lo: v(i, j, 0),
                        top_hi: v(i, j, 1),
                        foot_lo: e(2, i),
                        foot_hi: e(2, i + 1),
                        lo_speaks_at_top: true,
                    };
                    wall(shape, out, FarDir::NegZ, [i, 0], [i + 1, 0], ends);
                }
                if j == q - 1 && shape.edge_wall(3, i) && faces(FarDir::PosZ) {
                    let ends = WallEnds {
                        top_lo: v(i, j, 2),
                        top_hi: v(i, j, 3),
                        foot_lo: e(3, i),
                        foot_hi: e(3, i + 1),
                        lo_speaks_at_top: false,
                    };
                    wall(shape, out, FarDir::PosZ, [i, q], [i + 1, q], ends);
                }
                // The riser to the next quad along x: this quad's corner 1
                // speaks for it at the low end of z, the next one's corner 2
                // at the high end.
                if i + 1 < q {
                    let (here, next) = (shape.top(i, j), shape.top(i + 1, j));
                    let (lo, hi) = ([i + 1, j], [i + 1, j + 1]);
                    if here > next && faces(FarDir::PosX) {
                        let ends = WallEnds {
                            top_lo: v(i, j, 1),
                            top_hi: v(i, j, 3),
                            foot_lo: v(i + 1, j, 0),
                            foot_hi: v(i + 1, j, 2),
                            lo_speaks_at_top: true,
                        };
                        wall(shape, out, FarDir::PosX, lo, hi, ends);
                    } else if next > here && faces(FarDir::NegX) {
                        let ends = WallEnds {
                            top_lo: v(i + 1, j, 0),
                            top_hi: v(i + 1, j, 2),
                            foot_lo: v(i, j, 1),
                            foot_hi: v(i, j, 3),
                            lo_speaks_at_top: false,
                        };
                        wall(shape, out, FarDir::NegX, lo, hi, ends);
                    }
                }
                // The riser to the next quad along z: the next one's corner
                // 0 speaks for it at the low end of x, this quad's corner 3
                // at the high end.
                if j + 1 < q {
                    let (here, next) = (shape.top(i, j), shape.top(i, j + 1));
                    let (lo, hi) = ([i, j + 1], [i + 1, j + 1]);
                    if here > next && faces(FarDir::PosZ) {
                        let ends = WallEnds {
                            top_lo: v(i, j, 2),
                            top_hi: v(i, j, 3),
                            foot_lo: v(i, j + 1, 0),
                            foot_hi: v(i, j + 1, 1),
                            lo_speaks_at_top: false,
                        };
                        wall(shape, out, FarDir::PosZ, lo, hi, ends);
                    } else if next > here && faces(FarDir::NegZ) {
                        let ends = WallEnds {
                            top_lo: v(i, j + 1, 0),
                            top_hi: v(i, j + 1, 1),
                            foot_lo: v(i, j, 2),
                            foot_hi: v(i, j, 3),
                            lo_speaks_at_top: true,
                        };
                        wall(shape, out, FarDir::NegZ, lo, hi, ends);
                    }
                }
            }
        }
    }
    if let Some(hidden) = hidden {
        let mut kept = start;
        for t in (start..out.len()).step_by(3) {
            if !(0..3).any(|k| hidden[out[t + k] as usize]) {
                out.copy_within(t..t + 3, kept);
                kept += 3;
            }
        }
        out.truncate(kept);
    }
}

/// One wall facing `dir`, standing between the grid corners `lo` and `hi`
/// (the low and the high end of its run), as its two fans
/// ([`patch_indices`]).
fn wall(
    shape: &PatchShape,
    out: &mut Vec<u16>,
    dir: FarDir,
    lo: [usize; 2],
    hi: [usize; 2],
    ends: WallEnds,
) {
    // Seen from in front, the low end of the run is on the left for the
    // walls facing -x and +z and on the right for the other two; with which
    // level the fan starts from, that settles the winding, and it is the
    // same for both fans (the second starts at the other end *and* the
    // other level).
    let lo_on_left = matches!(dir, FarDir::NegX | FarDir::PosZ);
    let as_walked = ends.lo_speaks_at_top != lo_on_left;
    let mut triangle = |centre: u16, a: u16, b: u16| {
        if as_walked {
            out.extend([centre, a, b]);
        } else {
            out.extend([centre, b, a]);
        }
    };
    let (speaks_lo, from_hi, speaks_hi, from_lo) = if ends.lo_speaks_at_top {
        (ends.top_lo, ends.top_hi, ends.foot_hi, ends.foot_lo)
    } else {
        (ends.foot_lo, ends.foot_hi, ends.top_hi, ends.top_lo)
    };
    // From the corner that speaks at the low end: the upright edge at the
    // high end, from this corner's level to the other.
    let (cuts, n) = shape.between(hi, from_hi, speaks_hi);
    let mut last = from_hi;
    for &next in cuts[..n].iter().chain([&speaks_hi]) {
        triangle(speaks_lo, last, next);
        last = next;
    }
    // From the corner that speaks at the high end: the upright edge at the
    // low end, back to the first corner.
    let (cuts, n) = shape.between(lo, from_lo, speaks_lo);
    let mut last = from_lo;
    for &next in cuts[..n].iter().chain([&speaks_lo]) {
        triangle(speaks_hi, last, next);
        last = next;
    }
}

/// How many different vertices `indices` name: what a GPU that shaded every
/// vertex of a draw once would shade for it.
pub fn distinct_vertices(indices: &[u16]) -> u32 {
    let mut seen = [false; FAR_PATCH_VERTICES];
    let mut n = 0;
    for &i in indices {
        if !std::mem::replace(&mut seen[i as usize], true) {
            n += 1;
        }
    }
    n
}

/// How many vertices a GPU would shade for `indices` if it kept only the
/// last `window` vertices it shaded, oldest out first: the cost of an index
/// list on hardware whose vertex cache is small, which is why
/// [`patch_indices`] walks in bands. A measurement's model, not a rule: the
/// M3 behaves as though its window were some 64 vertices
/// (`docs/PHASE3_ARCHITECTURE.md` §9.8).
pub fn shaded_with_cache(indices: &[u16], window: usize) -> u64 {
    // When each vertex was last shaded, as the count of vertices shaded.
    let mut shaded_at = [u64::MAX; FAR_PATCH_VERTICES];
    let mut shaded = 0u64;
    for &i in indices {
        let at = &mut shaded_at[i as usize];
        if *at == u64::MAX || shaded - *at >= window as u64 {
            shaded += 1;
            *at = shaded;
        }
    }
    shaded
}

/// One patch's triangles on the GPU: where its index list is, how long, how
/// many different vertices it names, and which walls it holds
/// ([`patch_indices`]'s `facing`).
#[derive(Clone, Copy, Debug)]
struct IndexList {
    /// Where it starts and how much room it has, in units of two indices --
    /// four bytes, which a buffer write is aligned to.
    at: u32,
    units: u32,
    /// Indices in it.
    count: u32,
    vertices: u32,
    made_for: ListFor,
}

/// What a patch's triangles were made for: the walls an eye is shown
/// ([`walls_drawn`]), and -- for an eye inside the voxels' box -- the box
/// the patch reaches into, whose hidden corners' triangles are left out
/// ([`patch_indices`]). The box is `[min, max]` with x and z measured from
/// the patch's own corner and y in world blocks, so it is the same numbers
/// for as long as neither moves.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ListFor {
    pub facing: [bool; 4],
    pub cut: Option<[Vec3; 2]>,
}

impl ListFor {
    /// What the triangles of a patch whose box is `b` are made for, for an
    /// eye at `eye`, given the voxels' box `hole` (all three relative to
    /// one anchor, whose height is `anchor_y`): the walls the eye is shown
    /// ([`walls_drawn`]), and -- while hidden corners go above the box
    /// (`raised`), which is while the eye is in it ([`hidden_height`]) --
    /// the box to leave their triangles out for.
    pub fn of(b: &Aabb, hole: Option<&Aabb>, raised: bool, eye: Vec3, anchor_y: f32) -> Self {
        let cut = hole.filter(|h| raised && reaches_into(b, h)).map(|h| {
            [h.min, h.max].map(|p| Vec3::new(p.x - b.min.x, p.y + anchor_y, p.z - b.min.z))
        });
        Self {
            facing: walls_drawn(b, hole, eye),
            cut,
        }
    }

    /// The triangles of a patch of `shape` with `quad`-wide quads, made for
    /// this ([`patch_indices`]).
    pub fn indices(&self, shape: &PatchShape, quad: f32, out: &mut Vec<u16>) {
        let hidden = self
            .cut
            .map(|[min, max]| hidden_vertices(shape, quad, (min, max)));
        patch_indices(shape, self.facing, hidden.as_deref(), out);
    }
}

/// One draw of this frame: a patch's slot (the instance, by which `far.wgsl`
/// finds its quads) and its index list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Draw {
    slot: u32,
    first_index: u32,
    count: u32,
}

/// What one frame of the far terrain costs to issue.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FarCost {
    /// Draws: one a patch in view.
    pub draws: u32,
    /// Vertices the draws name -- each once a draw, however many triangles
    /// share it. What the GPU shades if it keeps a draw's vertices; a GPU
    /// with a small vertex cache shades a few more
    /// ([`shaded_with_cache`]).
    pub vertices: u64,
    /// Indices: three a triangle.
    pub indices: u64,
}

/// Lists made again in one frame for a patch that holds walls the eye no
/// longer sees the front of. **Chosen, not derived**: such a list is
/// correct, only longer than it need be, so it can wait its turn; a list
/// that lacks a wall the eye does see cannot, and is made again at once.
const LAZY_LISTS: u32 = 2;

/// The far terrain on the GPU: every held patch's quads in one storage
/// buffer ([`dense_patch`]), every patch's triangles in one index buffer
/// ([`patch_indices`]), and the patches drawn this frame.
///
/// There is no vertex buffer. `far.wgsl` makes a vertex from its index and
/// finds its patch's quads by the instance index, which a draw sets to the
/// patch's slot. Both are sound because every draw here is direct
/// (`scripts/check-architecture.sh`, Rule 5).
pub struct FarTerrain {
    cells: wgpu::Buffer,
    patches: wgpu::Buffer,
    params: wgpu::Buffer,
    indices: wgpu::Buffer,
    /// Room in `indices`, in units of two.
    index_slab: SlabAllocator,
    bind_group: wgpu::BindGroup,
    capacity: u32,
    /// Slots not holding a patch, handed out last-freed first.
    free: Vec<u32>,
    /// The voxels' hole, from the last [`set_params`](Self::set_params),
    /// relative to `anchor`.
    hole: Option<Aabb>,
    /// Each occupied slot's box relative to `anchor`, for culling; `None`
    /// where the slot is free.
    boxes: Vec<Option<Aabb>>,
    /// Each occupied slot's patch in world terms -- what `boxes` and the
    /// GPU records are re-derived from on a [`rebase`](Self::rebase) -- and
    /// its triangles.
    placed: Vec<Option<PlacedPatch>>,
    /// The last [`set_params`](Self::set_params), in world terms, for the
    /// same reason.
    params_world: FarParams,
    /// The render anchor (`crate::anchor`) the GPU records, `hole` and
    /// `boxes` are relative to.
    anchor: Anchor,
    /// This frame's draws, from the last [`prepare`](Self::prepare).
    draws: Vec<Draw>,
    /// What they cost.
    cost: FarCost,
    /// Whether the far terrain can be seen at all
    /// ([`set_shown`](Self::set_shown)).
    shown: bool,
    /// Whether hidden vertices were last sent above the box rather than
    /// under it ([`hidden_height`]): what `params` tells `far.wgsl`. Under
    /// it until [`prepare`](Self::prepare) says otherwise.
    raised: bool,
    /// Where the eye was at the last [`prepare`](Self::prepare), relative
    /// to `anchor`: what a patch inserted since has its walls chosen for.
    eye: Option<Vec3>,
    /// An index list being made.
    scratch: Vec<u16>,
}

/// A patch as it was inserted: enough to rewrite its `PatchGpu` record and
/// its box, to make its triangles again, and to draw it.
#[derive(Clone, Debug)]
struct PlacedPatch {
    origin: [i64; 2],
    quad: f32,
    skirt: f32,
    /// Lowest and highest point of any face, skirt included.
    lo: f32,
    hi: f32,
    shape: PatchShape,
    /// Its triangles on the GPU, once it has been in view
    /// ([`FarTerrain::prepare`]) or was inserted with the eye known.
    list: Option<IndexList>,
}

impl PlacedPatch {
    fn of(patch: &FarPatch<'_>) -> Self {
        Self::with_shape(
            patch,
            PatchShape::of(&dense_patch(patch.faces), patch.skirt),
        )
    }

    fn with_shape(patch: &FarPatch<'_>, shape: PatchShape) -> Self {
        let (lo, hi) = shape.min_max();
        Self {
            origin: patch.origin,
            quad: patch.quad,
            skirt: patch.skirt,
            lo,
            hi,
            shape,
            list: None,
        }
    }

    /// The `(x, z)` origin relative to `anchor`: the one exact integer
    /// subtraction ([`anchor::offset_i64`]), then a small `f32`.
    fn origin_relative(&self, anchor: Anchor) -> [f32; 2] {
        let o = anchor::offset_i64([self.origin[0], 0, self.origin[1]], anchor);
        [o.x, o.z]
    }

    fn gpu(&self, anchor: Anchor) -> PatchGpu {
        PatchGpu {
            origin: self.origin_relative(anchor),
            quad: self.quad,
            skirt: self.skirt,
        }
    }

    /// The patch's box relative to `anchor`: its square of ground, from the
    /// bottom of its lowest wall to its highest top. The heights are
    /// absolute (a quad carries its own, and a rebase leaves the quads
    /// alone), so the anchor's `y` comes off here, as `far.wgsl` takes it
    /// off every vertex.
    fn aabb(&self, anchor: Anchor) -> Aabb {
        let [ox, oz] = self.origin_relative(anchor);
        let size = self.quad * FAR_QUADS as f32;
        let dy = anchor[1] as f32;
        Aabb {
            min: Vec3::new(ox, self.lo - dy, oz),
            max: Vec3::new(ox + size, self.hi - dy, oz + size),
        }
    }
}

/// Whether a patch's triangles are made again this frame, when they are
/// wanted for `wanted` and were made for `held` (`None`: it has no list
/// yet). At once when it has none, lacks a wall the eye can see, or was cut
/// for another box; and when it only holds walls the eye has left behind,
/// while this frame has `turns` left ([`LAZY_LISTS`]).
fn made_again(held: Option<ListFor>, wanted: ListFor, turns: &mut u32) -> bool {
    let Some(held) = held else {
        return true;
    };
    if held == wanted {
        return false;
    }
    // Another box, or none: the triangles left out are other ones.
    let lacks = (0..4).any(|d| wanted.facing[d] && !held.facing[d]);
    held.cut != wanted.cut || lacks || std::mem::replace(turns, turns.saturating_sub(1)) > 0
}

/// Bytes one patch's quads take in the cells buffer.
const SLOT_BYTES: u64 = FAR_SLOT_WORDS as u64 * 4;

/// The walls of a patch whose box is `b` that are drawn for an eye at
/// `eye`: those that can face it ([`walls_facing`]) -- and all four where
/// the patch reaches into the voxels' box, since the join there moves
/// corners about ([`join`]) and a riser between moved corners faces
/// whichever way they leave it. The GPU culls those by where they end up,
/// as it always did.
pub fn walls_drawn(b: &Aabb, hole: Option<&Aabb>, eye: Vec3) -> [bool; 4] {
    if hole.is_some_and(|h| reaches_into(b, h)) {
        [true; 4]
    } else {
        walls_facing(b, eye)
    }
}

/// Whether the ground of the patch whose box is `b` reaches into the box
/// `hole`, as seen from above.
fn reaches_into(b: &Aabb, hole: &Aabb) -> bool {
    b.min.x < hole.max.x && b.max.x > hole.min.x && b.min.z < hole.max.z && b.max.z > hole.min.z
}

impl FarTerrain {
    /// Room for `capacity` patches and `index_capacity` indices, placed
    /// against the render anchor `anchor` until [`rebase`](Self::rebase)
    /// moves it.
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        (capacity, index_capacity): (u32, u32),
        anchor: Anchor,
    ) -> Self {
        let storage = |label, size: u64| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: size.max(16),
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let cells = storage("far-cells", SLOT_BYTES * capacity as u64);
        let patches = storage(
            "far-patches",
            std::mem::size_of::<PatchGpu>() as u64 * capacity as u64,
        );
        let params = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("far-params"),
            size: std::mem::size_of::<ParamsGpu>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let params_world = FarParams {
            hole: None,
            materials: PLACEHOLDER_MATERIALS,
        };
        queue.write_buffer(
            &params,
            0,
            bytemuck::bytes_of(&ParamsGpu::new(params_world, anchor, false)),
        );
        let index_units = index_capacity.div_ceil(2).max(2);
        let indices = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("far-indices"),
            size: index_units as u64 * 4,
            usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let layout = far_bind_group_layout(device);
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("far-bind-group"),
            layout: &layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: patches.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: params.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: cells.as_entire_binding(),
                },
            ],
        });
        Self {
            cells,
            patches,
            params,
            indices,
            index_slab: SlabAllocator::new(index_units),
            bind_group,
            capacity,
            free: (0..capacity).rev().collect(),
            boxes: vec![None; capacity as usize],
            placed: (0..capacity).map(|_| None).collect(),
            params_world,
            anchor,
            draws: Vec::new(),
            cost: FarCost::default(),
            shown: true,
            raised: false,
            hole: None,
            eye: None,
            scratch: Vec::new(),
        }
    }

    /// A far terrain holding exactly `patches`, sized for them: what a
    /// one-shot caller wants (a screenshot, the bench, a golden test).
    pub fn holding(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        patches: &[FarPatch<'_>],
        anchor: Anchor,
    ) -> Self {
        let placed: Vec<PlacedPatch> = patches.iter().map(PlacedPatch::of).collect();
        // Room for every patch's longest list -- all four walls -- and for
        // one more beside the longest, since a list is made again before
        // the one it replaces is let go ([`prepare`](Self::prepare)).
        let mut scratch = Vec::new();
        let lists: Vec<u32> = placed
            .iter()
            .map(|p| {
                scratch.clear();
                patch_indices(&p.shape, [true; 4], None, &mut scratch);
                scratch.len() as u32 + 1
            })
            .collect();
        let room = lists.iter().sum::<u32>() + lists.iter().max().copied().unwrap_or(0);
        let mut terrain = Self::new(device, queue, (patches.len().max(1) as u32, room), anchor);
        for patch in patches {
            terrain
                .insert(queue, *patch)
                .expect("sized for these patches");
        }
        terrain
    }

    /// Whether any of the far terrain can be seen from where the eye is --
    /// the caller's to know (`cubara_world::visibility::Sight::open_to_sky`).
    /// While it cannot, [`prepare`](Self::prepare) culls nothing and draws
    /// nothing: an eye shut in underground pays for none of it (issue #424).
    /// The patches stay where they are, so it is back the frame this is set
    /// again.
    pub fn set_shown(&mut self, shown: bool) {
        self.shown = shown;
    }

    /// The render anchor the records, hole and boxes are relative to.
    pub fn anchor(&self) -> Anchor {
        self.anchor
    }

    /// Re-express every patch, the hole and their boxes against `anchor`
    /// (issue #379 decision 2). The quads are untouched -- they are whole
    /// quads from their patch's corner and absolute heights, and `far.wgsl`
    /// subtracts `Frame.anchor.y` from each; what is rewritten is one
    /// 16-byte record per slot -- all of them, in **one** `write_buffer` of
    /// `capacity * 16` bytes, which costs less than a frame's own indirect
    /// upload. Not spread over frames: a patch drawn against the old anchor
    /// while the eye is measured from the new one would be 4,096 blocks off,
    /// the very thing the anchor exists to prevent; and not deferred to each
    /// patch's next upload, because a patch at the horizon may not be
    /// re-uploaded for minutes. The bounded single write is the cheapest
    /// form that is also correct on the rebase frame itself. A no-op for the
    /// anchor already in use.
    pub fn rebase(&mut self, queue: &wgpu::Queue, anchor: Anchor) {
        if anchor == self.anchor {
            return;
        }
        self.anchor = anchor;
        // Measured from the old anchor: the next `prepare` says where it is.
        self.eye = None;
        let records: Vec<PatchGpu> = self
            .placed
            .iter()
            .map(|p| {
                p.as_ref()
                    .map_or(bytemuck::Zeroable::zeroed(), |p| p.gpu(anchor))
            })
            .collect();
        queue.write_buffer(&self.patches, 0, bytemuck::cast_slice(&records));
        for (slot, placed) in self.placed.iter().enumerate() {
            self.boxes[slot] = placed.as_ref().map(|p| p.aabb(anchor));
        }
        self.hole = self
            .params_world
            .hole
            .map(|(min, max)| hole_aabb(min, max, anchor));
        queue.write_buffer(
            &self.params,
            0,
            bytemuck::bytes_of(&ParamsGpu::new(self.params_world, anchor, self.raised)),
        );
    }

    /// Upload a patch. `None` when every slot is taken or its triangles do
    /// not fit -- the caller decides what gives way, since it is the one
    /// that knows which patches matter.
    pub fn insert(&mut self, queue: &wgpu::Queue, patch: FarPatch<'_>) -> Option<FarSlot> {
        let slot = *self.free.last()?;
        let words = dense_patch(patch.faces);
        let mut placed = PlacedPatch::with_shape(&patch, PatchShape::of(&words, patch.skirt));
        let aabb = placed.aabb(self.anchor);
        // With the eye known, its triangles go up with it, so that turning
        // to look at it costs nothing; a one-shot caller's are made by the
        // `prepare` that first finds it in view.
        if let Some(eye) = self.eye {
            let made_for = self.list_for(&aabb, eye);
            placed.list = Some(self.upload_list(queue, &placed, made_for)?);
        }
        self.free.pop();
        queue.write_buffer(
            &self.cells,
            SLOT_BYTES * slot as u64,
            bytemuck::cast_slice(&words),
        );
        queue.write_buffer(
            &self.patches,
            std::mem::size_of::<PatchGpu>() as u64 * slot as u64,
            bytemuck::bytes_of(&placed.gpu(self.anchor)),
        );
        self.boxes[slot as usize] = Some(aabb);
        self.placed[slot as usize] = Some(placed);
        Some(FarSlot(slot))
    }

    /// What the triangles of a patch whose box is `b` are made for, for an
    /// eye at `eye` ([`ListFor::of`]).
    fn list_for(&self, b: &Aabb, eye: Vec3) -> ListFor {
        ListFor::of(
            b,
            self.hole.as_ref(),
            self.raised,
            eye,
            self.anchor[1] as f32,
        )
    }

    /// Make the triangles of `placed` for `made_for` and put them in the
    /// index buffer. `None`: no room.
    fn upload_list(
        &mut self,
        queue: &wgpu::Queue,
        placed: &PlacedPatch,
        made_for: ListFor,
    ) -> Option<IndexList> {
        self.scratch.clear();
        made_for.indices(&placed.shape, placed.quad, &mut self.scratch);
        let count = self.scratch.len() as u32;
        let vertices = distinct_vertices(&self.scratch);
        // A whole number of units: the odd index out is drawn by nothing.
        if count % 2 == 1 {
            self.scratch.push(0);
        }
        let units = self.scratch.len() as u32 / 2;
        let at = self.index_slab.alloc(units)?;
        queue.write_buffer(
            &self.indices,
            at as u64 * 4,
            bytemuck::cast_slice(&self.scratch),
        );
        Some(IndexList {
            at,
            units,
            count,
            vertices,
            made_for,
        })
    }

    /// Free a slot. The patch in it stops being drawn from the next
    /// [`prepare`](Self::prepare).
    pub fn remove(&mut self, slot: FarSlot) {
        if self.boxes[slot.0 as usize].take().is_some() {
            if let Some(list) = self.placed[slot.0 as usize].take().and_then(|p| p.list) {
                self.index_slab.free(list.at, list.units);
            }
            self.free.push(slot.0);
        }
    }

    pub fn set_params(&mut self, queue: &wgpu::Queue, params: FarParams) {
        self.params_world = params;
        self.hole = params
            .hole
            .map(|(min, max)| hole_aabb(min, max, self.anchor));
        queue.write_buffer(
            &self.params,
            0,
            bytemuck::bytes_of(&ParamsGpu::new(params, self.anchor, self.raised)),
        );
    }

    /// Decide what is drawn this frame: every occupied slot whose box the
    /// frustum can see, nearest to `eye` first -- so near ground fills the
    /// depth buffer before the distant ground it hides is drawn -- and of
    /// each, the walls that can face the eye ([`walls_drawn`]). Returns how
    /// many patches. `frustum` and `eye` are anchor-relative, like the boxes
    /// (issue #379 decision 5).
    /// Patches wholly inside the voxels' hole are not drawn at all.
    ///
    /// A patch's triangles are made for where the eye is. Its list is made
    /// again, here and at once, when the eye has come round to a wall the
    /// list lacks -- which takes the eye crossing the patch's own span of x
    /// or z, so a few patches a second in flight -- and, at
    /// [`LAZY_LISTS`] a frame, when it holds walls the eye has left behind.
    pub fn prepare(&mut self, queue: &wgpu::Queue, frustum: &Frustum, eye: Vec3) -> u32 {
        self.eye = Some(eye);
        // Where the hidden vertices go depends on the eye and on the ground
        // over the box, so it is settled here, per frame; it changes only
        // when the eye enters or leaves the box or the ground crosses its
        // floor, and is written only then.
        if let Some(hole) = self.hole.filter(|_| self.shown) {
            let lowest = lowest_over(&self.boxes, &hole);
            let raised = hidden_height(hole.min, hole.max, eye, lowest) > hole.max.y;
            if raised != self.raised {
                self.raised = raised;
                queue.write_buffer(
                    &self.params,
                    0,
                    bytemuck::bytes_of(&ParamsGpu::new(self.params_world, self.anchor, raised)),
                );
            }
        }
        let order = slots_to_draw(self.shown, &self.boxes, frustum, self.hole.as_ref(), eye);
        self.draws.clear();
        self.cost = FarCost::default();
        let mut lazy = LAZY_LISTS;
        for &slot in &order {
            let Some(aabb) = self.boxes[slot as usize] else {
                continue;
            };
            let made_for = self.list_for(&aabb, eye);
            let Some(mut placed) = self.placed[slot as usize].take() else {
                continue;
            };
            if made_again(placed.list.map(|l| l.made_for), made_for, &mut lazy) {
                // The new one first, the old one let go after: if there is
                // no room, the old list stays as it is.
                if let Some(list) = self.upload_list(queue, &placed, made_for) {
                    if let Some(old) = placed.list.replace(list) {
                        self.index_slab.free(old.at, old.units);
                    }
                }
            }
            if let Some(list) = placed.list {
                self.draws.push(Draw {
                    slot,
                    first_index: list.at * 2,
                    count: list.count,
                });
                self.cost.draws += 1;
                self.cost.vertices += list.vertices as u64;
                self.cost.indices += list.count as u64;
            }
            self.placed[slot as usize] = Some(placed);
        }
        order.len() as u32
    }

    /// Patches held.
    pub fn len(&self) -> usize {
        self.boxes.iter().filter(|b| b.is_some()).count()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn capacity(&self) -> u32 {
        self.capacity
    }

    /// Indices held, and room for.
    pub fn index_usage(&self) -> (u32, u32) {
        let held = self
            .placed
            .iter()
            .flatten()
            .filter_map(|p| p.list)
            .map(|l| l.units * 2)
            .sum();
        (held, self.index_slab.capacity() * 2)
    }

    /// Patches drawn this frame, from the last [`prepare`](Self::prepare).
    pub fn drawn(&self) -> u32 {
        self.draws.len() as u32
    }

    /// Triangles drawn this frame: the tops of the patches in view and the
    /// walls that can face the eye.
    pub fn drawn_triangles(&self) -> u64 {
        self.cost.indices / 3
    }

    /// What this frame's far terrain costs to issue.
    pub fn drawn_cost(&self) -> FarCost {
        self.cost
    }

    /// Draw this frame's patches. The pipeline and bind group 0 (the
    /// camera) are the caller's to set.
    pub(crate) fn encode(&self, pass: &mut wgpu::RenderPass<'_>) {
        if self.draws.is_empty() {
            return;
        }
        pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint16);
        pass.set_bind_group(1, &self.bind_group, &[]);
        for draw in &self.draws {
            pass.draw_indexed(
                draw.first_index..draw.first_index + draw.count,
                0,
                draw.slot..draw.slot + 1,
            );
        }
    }
}

/// `far.wgsl`'s `vs_main`, as far as a vertex's position: where the vertex
/// at grid corner `at` of a patch at `origin` with `quad`-wide quads and a
/// skirt `skirt` deep is put, given its height `y`, which corner of its quad
/// it is (`corner`, [`PatchVertex`]), the voxels' box `hole` (`None`: no
/// box) and the height hidden vertices go to ([`hidden_height`]). In world
/// blocks; the shader does the same with the render anchor taken off
/// everything.
///
/// A vertex serves a quad's top and every riser beside it, so the rule is
/// the one a top's corner always had: strictly inside the box it is hung
/// from the box's side or hidden ([`join`]).
pub fn place(
    at: [i32; 2],
    corner: u8,
    y: f32,
    (origin, quad, skirt): ([f32; 2], f32, f32),
    hole: Option<(Vec3, Vec3)>,
    hidden: f32,
) -> Vec3 {
    let grid = |g: [i32; 2]| {
        [
            origin[0] + g[0] as f32 * quad,
            origin[1] + g[1] as f32 * quad,
        ]
    };
    let [x, z] = grid(at);
    let world = Vec3::new(x, y, z);
    match hole.and_then(|hole| joined(at, corner, world, quad, hole)) {
        None => world,
        Some(Join::Skirt(to)) => {
            let [x, z] = grid(to);
            Vec3::new(x, y - skirt, z)
        }
        Some(Join::Hidden) => Vec3::new(x, hidden, z),
    }
}

/// What the join does with the vertex at grid corner `at`, standing at
/// `world`: nothing (`None`) unless it is strictly inside the box
/// `(min, max)`, and then [`join`]'s answer.
fn joined(
    at: [i32; 2],
    corner: u8,
    world: Vec3,
    quad: f32,
    (min, max): (Vec3, Vec3),
) -> Option<Join> {
    (world.cmpgt(min).all() && world.cmplt(max).all()).then(|| {
        let lo = [(world.x - min.x) / quad, (world.z - min.z) / quad];
        let hi = [(max.x - world.x) / quad, (max.z - world.z) / quad];
        join(at, corner, lo, hi)
    })
}

/// Of every vertex of a patch of `shape` with `quad`-wide quads, whether
/// the join with the box `hole` sends it out of sight ([`Join::Hidden`]).
/// The box is measured from the patch's own corner in x and z, and its
/// heights are the world's, as the shape's are.
pub fn hidden_vertices(shape: &PatchShape, quad: f32, hole: (Vec3, Vec3)) -> Vec<bool> {
    (0..FAR_PATCH_VERTICES)
        .map(|v| {
            let pv = PatchVertex::of(v);
            let world = Vec3::new(pv.at[0] as f32 * quad, shape.y(v), pv.at[1] as f32 * quad);
            joined(pv.at, pv.corner, world, quad, hole) == Some(Join::Hidden)
        })
        .collect()
}

/// Where every vertex of a patch is ([`place`]), for a patch of `shape`.
pub fn patch_positions(
    shape: &PatchShape,
    patch: ([f32; 2], f32, f32),
    hole: Option<(Vec3, Vec3)>,
    hidden: f32,
) -> Vec<Vec3> {
    (0..FAR_PATCH_VERTICES)
        .map(|v| {
            let pv = PatchVertex::of(v);
            place(pv.at, pv.corner, shape.y(v), patch, hole, hidden)
        })
        .collect()
}

/// Where `far.wgsl` puts a vertex that lies strictly inside the voxels' box
/// -- the join of `docs/PROPOSAL_FAR_VIEW.md` §3.4, as a function so it can be
/// tested. `far.wgsl`'s `vs_main` is this, line for line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Join {
    /// The first ring inside: straight under the grid vertex `[i, j]` on the
    /// box's side, a skirt's depth down. With the vertices on the side
    /// itself that makes a skirt, which closes the seam to the voxels.
    Skirt([i32; 2]),
    /// Deeper: where the eye sees only its underside, which is culled --
    /// above the box for an eye inside it, under it otherwise.
    Hidden,
}

/// [`Join`] for the grid vertex `at` of a patch, `lo` quads inside the box's
/// low sides along x and z and `hi` quads inside its high ones; `corner` is
/// which corner of its quad it is (bit 0 the high end of x, bit 1 of z).
///
/// **A corner folds onto a side only along an axis where its quad touches
/// that side**: one quad inside it is the quad's own end towards the side
/// (the high end of x for the low side), and a quad's far end is hidden like
/// the rest. Shared corners are the reason: a corner serves the quad's top
/// and the risers on four sides, so one that the next quad in folds too would
/// stand a riser between two quads' skirts in the side's own plane, and a
/// hidden corner beside it would pull that riser up into the sky -- a spike
/// the eye inside the box sees the front of.
///
/// **Why not simply sink everything to the box's floor**, as this did until
/// issue #424: the triangles from the box's side down to the floor are a wall
/// a kilometre from the eye on every side, from the surface to a kilometre
/// below it, and its lit side faces inward. Above ground the voxels hide it.
/// From under the ground nothing does -- the owner's striped curtain. Raised
/// instead, the same triangles face away from an eye inside the box and
/// back-face culling drops them before a single fragment is shaded, which a
/// `discard` would not (`far.wgsl`).
pub fn join(at: [i32; 2], corner: u8, lo: [f32; 2], hi: [f32; 2]) -> Join {
    let quads = FAR_QUADS as i32;
    let mut to = at;
    let mut snapped = false;
    for a in 0..2 {
        // The step to the nearest side along this axis, in quads.
        let step = if hi[a] < lo[a] { hi[a] } else { -lo[a] }.round() as i32;
        let target = at[a] + step;
        let towards = (step < 0) == (corner >> a & 1 == 1);
        if step.abs() == 1 && towards && (0..=quads).contains(&target) {
            to[a] = target;
            snapped = true;
        }
    }
    if snapped {
        Join::Skirt(to)
    } else {
        Join::Hidden
    }
}

/// The height [`Join::Hidden`] vertices go to, for a box from `hole_min` to
/// `hole_max`, an eye at `eye`, and far terrain whose lowest point over the
/// box (skirts included) is `lowest`.
///
/// **Just above the box** when the eye is strictly inside it and all of that
/// ground is above its floor: the eye then sees only the underside of what
/// reaches up there, which is culled.
///
/// **Just under the box otherwise**, as it always was. For an eye outside
/// the box that is the side it cannot see. And where any ground lies under
/// the floor -- an eye a thousand blocks up, the floor cutting through the
/// hills -- that ground is not inside the box and stays where it is, so a
/// hidden vertex next to it has to stay next to it: raised, the triangle
/// between the two is a sheet two thousand blocks tall on the near side of
/// every hill (review of #427). Under the floor it is a step of a block. The
/// wall this leaves at the box's side is no taller than the ground stands
/// above the floor, and it is seen from above, where the voxels cover it.
pub fn hidden_height(hole_min: Vec3, hole_max: Vec3, eye: Vec3, lowest: f32) -> f32 {
    let eye_inside = eye.cmpgt(hole_min).all() && eye.cmplt(hole_max).all();
    if eye_inside && lowest > hole_min.y {
        hole_max.y + 1.0
    } else {
        hole_min.y - 1.0
    }
}

/// The voxels' hole as a culling box relative to `anchor`.
fn hole_aabb(min: [i32; 3], max: [i32; 3], anchor: Anchor) -> Aabb {
    Aabb {
        min: anchor::offset(min, anchor),
        max: anchor::offset(max, anchor),
    }
}

/// A patch's box: its square of ground, from the bottom of its skirt to its
/// highest vertex -- against the world origin, i.e. in world blocks.
#[cfg(test)]
fn patch_box(patch: &FarPatch<'_>) -> Aabb {
    PlacedPatch::of(patch).aabb(anchor::ORIGIN)
}

/// The lowest point, skirts included, of every patch standing over any of
/// the hole's ground -- [`hidden_height`]'s `lowest`. Infinity when none
/// does. A patch that only touches the hole's side counts too: that errs
/// towards "some ground is under the floor", which is the rule that is right
/// everywhere but underground.
pub fn lowest_over(boxes: &[Option<Aabb>], hole: &Aabb) -> f32 {
    boxes
        .iter()
        .flatten()
        .filter(|b| {
            b.min.x <= hole.max.x
                && b.max.x >= hole.min.x
                && b.min.z <= hole.max.z
                && b.max.z >= hole.min.z
        })
        .map(|b| b.min.y)
        .fold(f32::INFINITY, f32::min)
}

/// The slots drawn this frame, in the order they are drawn: none at all
/// while the far terrain is out of sight ([`FarTerrain::set_shown`]), else
/// what the frustum sees, nearest first, outside the hole.
fn slots_to_draw(
    shown: bool,
    boxes: &[Option<Aabb>],
    frustum: &Frustum,
    hole: Option<&Aabb>,
    eye: Vec3,
) -> Vec<u32> {
    if !shown {
        return Vec::new();
    }
    draw_order(boxes, visible_slots(boxes, frustum), hole, eye)
}

/// The occupied slots the frustum can see, in slot order.
fn visible_slots(boxes: &[Option<Aabb>], frustum: &Frustum) -> Vec<u32> {
    boxes
        .iter()
        .enumerate()
        .filter_map(|(slot, b)| {
            b.as_ref()
                .filter(|b| frustum.intersects_aabb(b))
                .map(|_| slot as u32)
        })
        .collect()
}

/// The visible slots to draw, nearest to `eye` first -- so near ground fills
/// the depth buffer before the distant ground it hides -- leaving out any
/// wholly inside the voxels' hole.
fn draw_order(
    boxes: &[Option<Aabb>],
    visible: Vec<u32>,
    hole: Option<&Aabb>,
    eye: Vec3,
) -> Vec<u32> {
    let bx = |slot: &u32| {
        boxes[*slot as usize]
            .as_ref()
            .expect("a visible slot is occupied")
    };
    let mut order: Vec<u32> = visible
        .into_iter()
        .filter(|slot| !hole.is_some_and(|h| contains(h, bx(slot))))
        .collect();
    let distance = |slot: &u32| {
        let b = bx(slot);
        (eye.clamp(b.min, b.max) - eye).length_squared()
    };
    order.sort_by(|a, b| distance(a).total_cmp(&distance(b)));
    order
}

fn contains(outer: &Aabb, inner: &Aabb) -> bool {
    outer.min.cmple(inner.min).all() && inner.max.cmple(outer.max).all()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{BTreeMap, HashMap};

    /// A cheap, fixed stream of numbers for the property tests.
    fn stream(seed: u64) -> impl FnMut(u32) -> u32 {
        let mut s = seed | 1;
        move |below: u32| {
            s ^= s >> 12;
            s ^= s << 25;
            s ^= s >> 27;
            ((s.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 33) % below as u64) as u32
        }
    }

    /// A face of each kind somewhere in a patch, from `next`.
    fn some_face(next: &mut impl FnMut(u32) -> u32) -> FarFace {
        let dir = FarDir::ALL[next(5) as usize];
        let (i0, j0) = (next(32) as u8, next(32) as u8);
        let (w, d) = (
            1 + next(32 - i0 as u32) as u8,
            1 + next(32 - j0 as u32) as u8,
        );
        let (i1, j1) = match dir {
            FarDir::Top => (i0 + w, j0 + d),
            FarDir::PosX | FarDir::NegX => (i0, j0 + d),
            FarDir::PosZ | FarDir::NegZ => (i0 + w, j0),
        };
        let wall = dir != FarDir::Top;
        let mix = if wall {
            [next(128) as u8, next(128) as u8]
        } else {
            [0, 0]
        };
        FarFace {
            dir,
            i0,
            j0,
            i1,
            j1,
            top: next(600) as i32 - 100,
            rise: if wall { 1 + next(40) } else { 0 },
            border: wall && next(4) == 0,
            mix,
            open: next(256) as u8,
        }
    }

    fn unit_top(i: u8, j: u8, top: i32) -> FarFace {
        FarFace {
            dir: FarDir::Top,
            i0: i,
            j0: j,
            i1: i + 1,
            j1: j + 1,
            top,
            rise: 0,
            border: false,
            mix: [255, 0],
            open: 255,
        }
    }

    /// One top over the whole patch.
    fn level(top: i32) -> FarFace {
        FarFace {
            i1: FAR_QUADS as u8,
            j1: FAR_QUADS as u8,
            ..unit_top(0, 0, top)
        }
    }

    /// The shader's constants and this module's must agree, or a vertex
    /// reads another patch's quads and the join steps off the patch.
    #[test]
    fn the_shader_agrees_on_the_patch_layout() {
        let wgsl = crate::haze::FAR_WGSL;
        for line in [
            format!("const QUADS: i32 = {FAR_QUADS};"),
            format!("const QUADS_U: u32 = {FAR_QUADS}u;"),
            format!("const CELL_VERTICES: u32 = {FAR_CELL_VERTICES}u;"),
            format!("const CELL_WORDS: u32 = {FAR_CELL_WORDS}u;"),
            format!("const SLOT_WORDS: u32 = {FAR_SLOT_WORDS}u;"),
            format!("const EDGE_AT: u32 = {EDGE_AT}u;"),
            format!("const EDGE_CORNERS: u32 = {FAR_EDGE_CORNERS}u;"),
            format!("const TOP_EPS: f32 = {TOP_EPS};"),
            format!("const TOP_EPS_OF: f32 = {TOP_EPS_OF};"),
        ] {
            assert!(wgsl.contains(&line), "far.wgsl no longer has: {line}");
        }
        // An index of 16 bits reaches every vertex of a patch.
        assert!(FAR_PATCH_VERTICES <= u16::MAX as usize + 1);
        // A slot is whole words of what it holds: 24 bytes a quad and a
        // word for every corner along the four edges.
        assert_eq!(FAR_SLOT_WORDS, 6 * FAR_CELLS + 4 * (FAR_QUADS + 1));
        // A wall is a whole number of blocks tall, so the strip of it that
        // is taken for a top is a small part of a block -- at the anchor's
        // height and at the furthest an anchor leaves -- and still many
        // times what an interpolated height is out by there.
        for height in [0.0f32, 600.0, 4096.0] {
            let strip = TOP_EPS.max(height * TOP_EPS_OF);
            assert!(strip <= 1.0 / 64.0, "{strip} blocks at {height}");
            assert!(strip >= 8.0 * height * 2f32.powi(-21), "{strip} at {height}");
        }
    }

    /// A patch of unit faces over `height`, as the mesher makes them for a
    /// patch of one level: a top on every quad, a wall of exactly the step
    /// between every two neighbours (standing on the higher, facing the
    /// lower), and a wall on every quad along the patch's edge hanging
    /// `edge_step` -- more where the ground inside is higher. What a face is
    /// made of, and how open it is, depends on where it is, so that a face
    /// read from the wrong quad shows.
    fn unit_faces(height: &dyn Fn(i32, i32) -> i32, edge_step: u32) -> Vec<FarFace> {
        let n = FAR_QUADS as i32;
        let mut faces = Vec::new();
        for j in 0..n {
            for i in 0..n {
                faces.push(FarFace {
                    open: (50 + (i * 5 + j * 3) % 200) as u8,
                    mix: [[255, 0], [0, 255], [0, 0]][((i + 2 * j) % 3) as usize],
                    ..unit_top(i as u8, j as u8, height(i, j))
                });
            }
        }
        let wall = |dir: FarDir, line: i32, k: i32, top: i32, rise: u32, border: bool| {
            let (i0, j0, i1, j1) = match dir {
                FarDir::PosX | FarDir::NegX => (line, k, line, k + 1),
                _ => (k, line, k + 1, line),
            };
            FarFace {
                dir,
                i0: i0 as u8,
                j0: j0 as u8,
                i1: i1 as u8,
                j1: j1 as u8,
                top,
                rise,
                border,
                mix: [
                    (10 + (line * 7 + k * 3 + dir as i32 * 11) % 100) as u8,
                    (20 + (line * 5 + k * 13 + dir as i32 * 3) % 100) as u8,
                ],
                open: (30 + (line * 11 + k * 7 + dir as i32 * 5) % 200) as u8,
            }
        };
        for k in 0..n {
            for line in 1..n {
                let (lo, hi) = (height(line - 1, k), height(line, k));
                if lo > hi {
                    faces.push(wall(FarDir::PosX, line, k, lo, (lo - hi) as u32, false));
                } else if hi > lo {
                    faces.push(wall(FarDir::NegX, line, k, hi, (hi - lo) as u32, false));
                }
                let (lo, hi) = (height(k, line - 1), height(k, line));
                if lo > hi {
                    faces.push(wall(FarDir::PosZ, line, k, lo, (lo - hi) as u32, false));
                } else if hi > lo {
                    faces.push(wall(FarDir::NegZ, line, k, hi, (hi - lo) as u32, false));
                }
            }
            for (dir, line, i, j) in [
                (FarDir::NegX, 0, 0, k),
                (FarDir::PosX, n, n - 1, k),
                (FarDir::NegZ, 0, k, 0),
                (FarDir::PosZ, n, k, n - 1),
            ] {
                let top = height(i, j);
                // Each edge a different step, so one read from the wrong
                // edge shows.
                let rise = edge_step + (dir as u32) * 3 + (k as u32 % 2);
                faces.push(wall(dir, line, k, top, rise, true));
            }
        }
        faces
    }

    /// Ground no two neighbouring quads of which are level.
    fn rolling(i: i32, j: i32) -> i32 {
        60 + 9 * ((i * 3 + j * 5) % 7) + ((i * j) % 5)
    }

    /// Ground with everything in it: level stretches, single steps, cliffs,
    /// pits and pillars a quad wide, from a fixed stream.
    fn rough(seed: u64) -> impl Fn(i32, i32) -> i32 {
        let mut next = stream(seed);
        let heights: Vec<i32> = (0..FAR_CELLS)
            .map(|_| match next(8) {
                0..=2 => 40,
                3 | 4 => 40 + next(3) as i32,
                5 => 40 + next(40) as i32,
                6 => 10,
                _ => 90 + next(2) as i32,
            })
            .collect();
        move |i, j| heights[(j * FAR_QUADS as i32 + i) as usize]
    }

    fn shape_of(height: &dyn Fn(i32, i32) -> i32, edge_step: u32, skirt: f32) -> PatchShape {
        PatchShape::of(&dense_patch(&unit_faces(height, edge_step)), skirt)
    }

    fn indices_of(shape: &PatchShape, facing: [bool; 4]) -> Vec<u16> {
        let mut out = Vec::new();
        patch_indices(shape, facing, None, &mut out);
        assert_eq!(out.len() % 3, 0);
        out
    }

    /// The triangles of a patch at `origin` drawn for an eye at `eye` with
    /// hidden corners going to `hidden`: every wall, less -- when that is
    /// above the box, as it is for an eye inside it -- the triangles with a
    /// hidden corner (`FarTerrain::list_for`).
    fn indices_in_the_box(
        shape: &PatchShape,
        (origin, quad): ([f32; 2], f32),
        hole: (Vec3, Vec3),
        hidden: f32,
    ) -> Vec<u16> {
        let from = Vec3::new(origin[0], 0.0, origin[1]);
        let cut = (hidden > hole.1.y)
            .then(|| hidden_vertices(shape, quad, (hole.0 - from, hole.1 - from)));
        let mut out = Vec::new();
        patch_indices(shape, [true; 4], cut.as_deref(), &mut out);
        out
    }

    /// A patch survives the words it travels in: every quad's height, light
    /// and wear, every wall's material, openness and facing -- on both the
    /// quads it stands between -- and the foot of every edge wall.
    #[test]
    fn a_patch_goes_up_as_its_quads() {
        let faces = unit_faces(&rolling, 2);
        let words = dense_patch(&faces);
        assert_eq!(words.len(), FAR_SLOT_WORDS);
        let n = FAR_QUADS as i32;
        let cell = |i: i32, j: i32| (j * n + i) as usize;
        let mut feet = [[i32::MAX; FAR_QUADS]; 4];
        for f in &faces {
            let (i, j) = (f.i0 as i32, f.j0 as i32);
            if f.dir == FarDir::Top {
                let w = cell(i, j) * FAR_CELL_WORDS;
                assert_eq!(cell_height(&words, cell(i, j)), f.top);
                assert_eq!((words[w] >> 18) & 0xFF, f.open as u32);
                assert_eq!(words[w + 1], f.mix[0] as u32 | (f.mix[1] as u32) << 8);
                continue;
            }
            let (own, other) = match f.dir {
                FarDir::PosX => ((i - 1, j), (i, j)),
                FarDir::NegX => ((i, j), (i - 1, j)),
                FarDir::PosZ => ((i, j - 1), (i, j)),
                _ => ((i, j), (i, j - 1)),
            };
            // This wall was made on the higher quad's height.
            assert_eq!(cell_height(&words, cell(own.0, own.1)), f.top, "{f:?}");
            let wall = Some((f.mix, f.open, f.dir));
            assert_eq!(
                cell_wall(&words, cell(own.0, own.1), side_of(f.dir)),
                wall,
                "{f:?}"
            );
            if f.border {
                let edge = EDGE_DIRS.iter().position(|&d| d == f.dir).unwrap();
                let along = if edge < 2 { j } else { i } as usize;
                feet[edge][along] = f.top - f.rise as i32;
            } else {
                // The quad it looks out over holds it too, on its own side
                // of the line.
                assert_eq!(
                    cell_wall(&words, cell(other.0, other.1), side_of(f.dir.opposite())),
                    wall,
                    "{f:?}"
                );
            }
        }
        // Under every corner of an edge: the lower of the two walls there.
        let shape = PatchShape::of(&words, 6.0);
        for (edge, feet) in feet.iter().enumerate() {
            for k in 0..FAR_EDGE_CORNERS {
                let low = [k.checked_sub(1), (k < FAR_QUADS).then_some(k)]
                    .into_iter()
                    .flatten()
                    .map(|quad| feet[quad])
                    .min()
                    .unwrap();
                let v = FAR_CELL_VERTICES + edge * FAR_EDGE_CORNERS + k;
                assert_eq!(shape.y(v), low as f32 - 6.0, "edge {edge}, corner {k}");
            }
        }
        // A merged top is every quad it covers, and a patch with no edge
        // walls hangs nothing.
        let words = dense_patch(&[level(77)]);
        assert!((0..FAR_CELLS).all(|c| cell_height(&words, c) == 77));
        assert!((0..4).all(|side| cell_wall(&words, 5, side).is_none()));
        let shape = PatchShape::of(&words, 6.0);
        assert!((FAR_CELL_VERTICES..FAR_PATCH_VERTICES).all(|v| shape.y(v).is_nan()));
        assert_eq!(indices_of(&shape, [true; 4]).len(), 6 * FAR_CELLS);
    }

    /// The mesher gives every quad a top, and the GPU's form relies on it: a
    /// patch that leaves one out is refused rather than drawn with a hole.
    #[test]
    #[should_panic(expected = "all under a top")]
    fn a_patch_with_a_quad_without_a_top_is_not_one() {
        dense_patch(&[unit_top(0, 0, 10)]);
    }

    /// Every vertex is where the shader's branches put it, and an edge
    /// vertex is under a corner of the quad whose wall it speaks for.
    #[test]
    fn a_vertex_is_a_corner_of_its_quad() {
        let q = FAR_QUADS as i32;
        for v in 0..FAR_PATCH_VERTICES {
            let pv = PatchVertex::of(v);
            let corner = PatchVertex::of(pv.cell * 4 + pv.corner as usize);
            assert_eq!(corner.at, pv.at, "{v} is at a corner of its quad");
            let Some((edge, k)) = pv.edge else {
                assert_eq!((pv.cell, pv.corner as usize, pv.side), (v / 4, v % 4, v % 4));
                continue;
            };
            match edge {
                0 => assert_eq!(pv.at, [0, k as i32]),
                1 => assert_eq!(pv.at, [q, k as i32]),
                2 => assert_eq!(pv.at, [k as i32, 0]),
                _ => assert_eq!(pv.at, [k as i32, q]),
            }
            // It speaks for the wall on its own edge.
            assert_eq!(CORNER_SIDES[pv.side], EDGE_DIRS[edge]);
        }
    }

    const PATCH: ([f32; 2], f32, f32) = ([64.0, -128.0], 4.0, 6.0);

    /// The triangles of `indices` that have an area, as the three vertices
    /// and where they are.
    fn solid_triangles(shape: &PatchShape, indices: &[u16]) -> Vec<([u16; 3], [Vec3; 3])> {
        let at = patch_positions(shape, PATCH, None, 0.0);
        indices
            .chunks(3)
            .map(|t| ([t[0], t[1], t[2]], [t[0], t[1], t[2]].map(|i| at[i as usize])))
            .filter(|(_, [a, b, c])| (*b - *a).cross(*c - *a).length() > 1e-4)
            .collect()
    }

    /// The way a triangle looks: the side it is wound counter-clockwise
    /// from, which is the side the far pipeline draws.
    fn facing_of([a, b, c]: [Vec3; 3]) -> FarDir {
        let n = (b - a).cross(c - a).normalize();
        FarDir::ALL
            .iter()
            .copied()
            .find(|d| d.normal().distance(n) < 1e-4)
            .unwrap_or_else(|| panic!("a triangle that faces no way: {a} {b} {c}"))
    }

    /// The faces a patch is drawn with, as unit pieces: for each direction
    /// and each quad or stretch of quad line, the highest and lowest point
    /// of the triangles there and their area.
    fn drawn_pieces(shape: &PatchShape) -> BTreeMap<(usize, i32, i32), (f32, f32, f32)> {
        let (origin, quad, _) = PATCH;
        let mut pieces: BTreeMap<_, (f32, f32, f32)> = BTreeMap::new();
        for (_, p) in solid_triangles(shape, &indices_of(shape, [true; 4])) {
            let dir = facing_of(p);
            let [a, b, c] = p;
            let centre = (a + b + c) / 3.0;
            let (x, z) = ((centre.x - origin[0]) / quad, (centre.z - origin[1]) / quad);
            let key = match dir {
                FarDir::Top => (x.floor() as i32, z.floor() as i32),
                FarDir::PosX | FarDir::NegX => (x.round() as i32, z.floor() as i32),
                _ => (x.floor() as i32, z.round() as i32),
            };
            let piece = pieces
                .entry((dir as usize, key.0, key.1))
                .or_insert((f32::MIN, f32::MAX, 0.0));
            piece.0 = piece.0.max(a.y.max(b.y).max(c.y));
            piece.1 = piece.1.min(a.y.min(b.y).min(c.y));
            piece.2 += (b - a).cross(c - a).length() / 2.0;
        }
        pieces
    }

    /// **The shared corners draw the faces the mesher makes**: the same tops
    /// and the same walls, as tall as the mesher says, on every quad and
    /// every line -- wound so that each is seen from the side it faces -- and
    /// nothing else with an area, and no face twice. A wall on the patch's
    /// edge hangs at least its step and a skirt, and no lower than the wall
    /// beside it does.
    #[test]
    fn the_shared_corners_draw_the_faces_the_mesher_makes() {
        let (_, quad, skirt) = PATCH;
        for (name, height) in [
            ("rolling", &rolling as &dyn Fn(i32, i32) -> i32),
            ("rough", &rough(7)),
        ] {
            let faces = unit_faces(height, 2);
            let drawn = drawn_pieces(&PatchShape::of(&dense_patch(&faces), skirt));
            // The foot of the wall on each edge beside each quad, less the
            // skirt.
            let feet: HashMap<(usize, i32), f32> = faces
                .iter()
                .filter(|f| f.border)
                .map(|f| {
                    let along = if f.dir.faces_x() { f.j0 } else { f.i0 };
                    ((f.dir as usize, along as i32), (f.top - f.rise as i32) as f32)
                })
                .collect();
            let mut expected = BTreeMap::new();
            for f in &faces {
                let key = (f.dir as usize, f.i0 as i32, f.j0 as i32);
                assert!(expected.insert(key, f).is_none(), "{name}: {f:?} twice");
                let Some(&(top, low, area)) = drawn.get(&key) else {
                    panic!("{name}: {f:?} is not drawn");
                };
                assert_eq!(top, f.top as f32, "{name}: {f:?}");
                if f.dir == FarDir::Top {
                    assert_eq!((low, area), (top, quad * quad), "{name}: {f:?}");
                } else if !f.border {
                    let rise = f.rise as f32;
                    assert_eq!((low, area), (top - rise, quad * rise), "{name}: {f:?}");
                } else {
                    // Under each end of it, the lower of its own foot and
                    // its neighbour's there -- so never less than its own
                    // step and skirt.
                    let k = if f.dir.faces_x() { f.j0 } else { f.i0 } as i32;
                    let foot = |k: i32| feet.get(&(f.dir as usize, k)).copied();
                    let own = foot(k).unwrap();
                    let under = [k - 1, k + 1]
                        .map(|beside| foot(beside).map_or(own, |f| f.min(own)) - skirt);
                    let trapezium = quad * ((top - under[0]) + (top - under[1])) / 2.0;
                    assert!(under.iter().all(|&u| u <= own - skirt));
                    assert_eq!(low, under[0].min(under[1]), "{name}: {f:?}");
                    assert!((area - trapezium).abs() < 1e-3, "{name}: {f:?}: {area}");
                }
            }
            let extra: Vec<_> = drawn.keys().filter(|k| !expected.contains_key(k)).collect();
            assert!(
                extra.is_empty(),
                "{name}: {} pieces are drawn that are no face, e.g. {:?}",
                extra.len(),
                extra.first()
            );
            assert!(expected.len() > 2_000, "{name}: {} faces", expected.len());
        }
    }

    /// A position as a key: the corners are on quarter blocks at the finest.
    fn spot(p: Vec3) -> [i64; 3] {
        [p.x, p.y, p.z].map(|v| (v * 16.0).round() as i64)
    }

    /// **No face ends in the middle of another's edge** -- the T-junction
    /// that left a pixel of sky open in the first shared corners, wherever
    /// risers of different heights met on one upright line. Every edge of
    /// every triangle is checked against every vertex the list draws, for
    /// every choice of walls an eye can be given: an edge may touch another
    /// vertex only at its ends.
    #[test]
    fn no_vertex_stands_in_the_middle_of_an_edge() {
        let mut checked = 0;
        for (height, edge_step) in [
            (&rolling as &dyn Fn(i32, i32) -> i32, 2),
            (&rough(7), 1),
            (&rough(0xC0FFEE), 9),
        ] {
            let shape = shape_of(height, edge_step, PATCH.2);
            let at = patch_positions(&shape, PATCH, None, 0.0);
            for mask in 0..16u32 {
                let facing = [0, 1, 2, 3].map(|d| mask >> d & 1 == 1);
                let indices = indices_of(&shape, facing);
                // The heights of the vertices drawn on each upright line.
                let mut columns: HashMap<[i64; 2], Vec<f32>> = HashMap::new();
                for &i in &indices {
                    let p = at[i as usize];
                    let [x, _, z] = spot(p);
                    columns.entry([x, z]).or_default().push(p.y);
                }
                for (t, p) in solid_triangles(&shape, &indices) {
                    for (a, b) in [(p[0], p[1]), (p[1], p[2]), (p[2], p[0])] {
                        let ([ax, _, az], [bx, _, bz]) = (spot(a), spot(b));
                        if [ax, az] != [bx, bz] {
                            // Not upright: it runs from one grid corner to
                            // a neighbouring one, and no vertex stands
                            // between two corners.
                            let step = ((ax - bx).abs().max((az - bz).abs()) as f32) / 16.0;
                            assert_eq!(step, PATCH.1, "{t:?}: an edge {a} to {b}");
                            continue;
                        }
                        let (lo, hi) = (a.y.min(b.y), a.y.max(b.y));
                        let inside = columns[&[ax, az]].iter().find(|&&y| y > lo && y < hi);
                        assert!(
                            inside.is_none(),
                            "walls {facing:?}: a vertex at {inside:?} stands on the edge from \
                             {a} to {b} of triangle {t:?}"
                        );
                        checked += 1;
                    }
                }
            }
        }
        assert!(checked > 100_000, "only {checked} upright edges");
    }

    /// **The patch is closed**: with every wall drawn, each edge of each
    /// triangle is an edge of another triangle too, end to end -- there is
    /// no rim for a ray to slip past, but the foot of the skirt, where the
    /// edge walls end and nothing is meant to be.
    #[test]
    fn every_edge_is_shared_but_the_skirts_foot() {
        for (height, edge_step) in [
            (&rolling as &dyn Fn(i32, i32) -> i32, 2),
            (&rough(7), 1),
            (&rough(0xC0FFEE), 9),
        ] {
            let shape = shape_of(height, edge_step, PATCH.2);
            let indices = indices_of(&shape, [true; 4]);
            let mut edges: HashMap<[[i64; 3]; 2], (u32, bool)> = HashMap::new();
            for (t, p) in solid_triangles(&shape, &indices) {
                for (a, b) in [(0, 1), (1, 2), (2, 0)] {
                    let mut ends = [spot(p[a]), spot(p[b])];
                    ends.sort();
                    let feet = [t[a], t[b]]
                        .iter()
                        .all(|&v| v as usize >= FAR_CELL_VERTICES);
                    let edge = edges.entry(ends).or_insert((0, true));
                    edge.0 += 1;
                    edge.1 &= feet;
                }
            }
            let open: Vec<_> = edges
                .iter()
                .filter(|(_, &(count, feet))| count < 2 && !feet)
                .collect();
            assert!(
                open.is_empty(),
                "{} edges belong to one triangle only, e.g. {:?}",
                open.len(),
                open.first()
            );
            // And the foot of the skirt is such a rim: the check can tell.
            let rim = edges.values().filter(|&&(count, _)| count < 2).count();
            assert!(rim >= 4 * FAR_QUADS, "a rim of {rim} edges");
        }
    }

    /// **Every wall is the colour of the corner its triangles start at**:
    /// for every triangle of a wall, its first vertex speaks for a wall
    /// ([`CORNER_SIDES`]) that faces the way the triangle does and is made of
    /// what the mesher's face on that line is -- and no other vertex of it
    /// could be taken for a top's, since they are not all at one height. A
    /// top's three are corners of one quad, at its height.
    #[test]
    fn a_wall_starts_at_a_corner_that_speaks_for_it() {
        let faces = unit_faces(&rough(7), 2);
        let words = dense_patch(&faces);
        let shape = PatchShape::of(&words, PATCH.2);
        let (origin, quad, _) = PATCH;
        let by_place: HashMap<(usize, i32, i32), &FarFace> = faces
            .iter()
            .map(|f| ((f.dir as usize, f.i0 as i32, f.j0 as i32), f))
            .collect();
        let (mut walls, mut tops) = (0, 0);
        for (t, p) in solid_triangles(&shape, &indices_of(&shape, [true; 4])) {
            let dir = facing_of(p);
            let first = PatchVertex::of(t[0] as usize);
            let level = t.iter().all(|&v| shape.y(v as usize) == shape.y(t[0] as usize));
            if dir == FarDir::Top {
                assert!(level, "{t:?}");
                assert!(
                    t.iter()
                        .all(|&v| (v as usize) < FAR_CELL_VERTICES && v / 4 == t[0] / 4),
                    "a top of more than one quad: {t:?}"
                );
                tops += 1;
                continue;
            }
            assert!(!level, "a wall all at one height: {t:?}");
            let centre = (p[0] + p[1] + p[2]) / 3.0;
            let (x, z) = ((centre.x - origin[0]) / quad, (centre.z - origin[1]) / quad);
            let key = match dir {
                FarDir::PosX | FarDir::NegX => (x.round() as i32, z.floor() as i32),
                _ => (x.floor() as i32, z.round() as i32),
            };
            let face = by_place[&(dir as usize, key.0, key.1)];
            assert_eq!(
                cell_wall(&words, first.cell, first.side),
                Some((face.mix, face.open, dir)),
                "{t:?} starts at {first:?}, which does not speak for {face:?}"
            );
            walls += 1;
        }
        assert!(walls > 3_000 && tops == 2 * FAR_CELLS, "{walls} {tops}");
    }

    /// The list for an eye is the list of everything, less the walls facing
    /// away from it: the same triangles in the same order.
    #[test]
    fn a_list_for_an_eye_leaves_out_the_walls_facing_away_and_nothing_else() {
        let shape = shape_of(&rough(7), 2, PATCH.2);
        let at = patch_positions(&shape, PATCH, None, 0.0);
        let all = indices_of(&shape, [true; 4]);
        for mask in 0..16u32 {
            let facing = [0, 1, 2, 3].map(|d| mask >> d & 1 == 1);
            let kept: Vec<u16> = all
                .chunks(3)
                .filter(|t| {
                    let dir = facing_of([t[0], t[1], t[2]].map(|i| at[i as usize]));
                    dir == FarDir::Top || facing[dir as usize - 1]
                })
                .flatten()
                .copied()
                .collect();
            assert_eq!(indices_of(&shape, facing), kept, "walls {facing:?}");
        }
        let none = indices_of(&shape, [false; 4]);
        assert_eq!(none.len(), 6 * FAR_CELLS, "the tops alone");
        assert!(all.len() > 3 * none.len(), "{} with every wall", all.len());
    }

    /// **A wall that can face the eye is always drawn**: for eyes all round
    /// a patch, over it and under it, every triangle whose front the eye is
    /// on is in the list made for that eye.
    #[test]
    fn a_wall_that_can_face_the_eye_is_always_drawn() {
        let shape = shape_of(&rough(7), 2, PATCH.2);
        let at = patch_positions(&shape, PATCH, None, 0.0);
        let all = solid_triangles(&shape, &indices_of(&shape, [true; 4]));
        let (lo, hi) = shape.min_max();
        let (origin, quad, _) = PATCH;
        let size = quad * FAR_QUADS as f32;
        let b = Aabb {
            min: Vec3::new(origin[0], lo, origin[1]),
            max: Vec3::new(origin[0] + size, hi, origin[1] + size),
        };
        let mut next = stream(0xFACE);
        let mut left_out = 0;
        for _ in 0..200 {
            let eye = Vec3::new(
                b.min.x - 200.0 + next(528) as f32,
                next(300) as f32 - 100.0,
                b.min.z - 200.0 + next(528) as f32,
            );
            let facing = walls_facing(&b, eye);
            let drawn: std::collections::HashSet<[u16; 3]> = indices_of(&shape, facing)
                .chunks(3)
                .map(|t| [t[0], t[1], t[2]])
                .collect();
            for (t, p) in &all {
                let front = (p[1] - p[0]).cross(p[2] - p[0]).dot(eye - p[0]) > 0.0;
                if front {
                    assert!(drawn.contains(t), "eye {eye}: {t:?} faces it and is left out");
                } else if !drawn.contains(t) {
                    left_out += 1;
                }
            }
        }
        let _ = at;
        assert!(left_out > 100_000, "only {left_out} triangles were left out");
    }

    /// The walk in bands keeps the corners a riser borrows warm: a GPU that
    /// remembers only the last 32 vertices it shaded shades a fifth more
    /// than the list names, and no fewer with a longer memory -- what is
    /// left is the risers between one band and the next. (Measured for the
    /// walk as it is, on ground with a step on every line: 4,920 of 4,228
    /// with a memory of 32 and 4,911 with 64 or more; bands of two rows
    /// 5,692; bands of eight 7,204 with 32 and 4,522 with 64.)
    #[test]
    fn a_small_vertex_cache_shades_little_more_than_the_list_names() {
        // The cache itself: a vertex shaded `window` vertices ago is gone.
        assert_eq!(shaded_with_cache(&[0, 1, 2, 0, 1, 2], 3), 3);
        assert_eq!(shaded_with_cache(&[0, 1, 2, 3, 0, 1], 3), 6);
        assert_eq!(shaded_with_cache(&[0, 1, 2, 3, 3, 1], 3), 4);
        assert_eq!(distinct_vertices(&[0, 1, 2, 3, 3, 1]), 4);
        for (height, edge_step) in [(&rolling as &dyn Fn(i32, i32) -> i32, 2), (&rough(7), 1)] {
            let shape = shape_of(height, edge_step, PATCH.2);
            for facing in [[true; 4], [true, false, true, false]] {
                let indices = indices_of(&shape, facing);
                let named = distinct_vertices(&indices) as f64;
                let (wide, narrow) = (
                    shaded_with_cache(&indices, 64) as f64,
                    shaded_with_cache(&indices, 32) as f64,
                );
                assert!(wide <= narrow && narrow >= named);
                assert!(narrow <= named * 1.2, "{narrow} of {named} at 32");
            }
        }
    }

    /// What a patch costs the CPU on its way to the GPU: its quads from its
    /// faces, and its triangles for one eye -- which is also what making a
    /// list again costs when the eye comes round a patch.
    ///
    /// ```bash
    /// cargo test --release -p cubara-render --lib patch_list_cost_report -- --ignored --nocapture
    /// ```
    #[test]
    #[ignore = "a measurement, not a check: prints what a patch's triangles cost to make"]
    fn patch_list_cost_report() {
        let faces = unit_faces(&rough(7), 2);
        let time = |what: &str, f: &mut dyn FnMut() -> usize| {
            let start = std::time::Instant::now();
            let mut n = 0;
            for _ in 0..2_000 {
                n = std::hint::black_box(f());
            }
            println!(
                "{what}: {:.1} us ({n})",
                start.elapsed().as_secs_f64() * 1e6 / 2_000.0
            );
        };
        time("dense_patch, words", &mut || dense_patch(&faces).len());
        let words = dense_patch(&faces);
        time("PatchShape::of, quads", &mut || {
            PatchShape::of(&words, 40.0).tops.len()
        });
        let shape = PatchShape::of(&words, 40.0);
        let mut out = Vec::new();
        for (name, facing) in [
            ("every wall", [true; 4]),
            ("two of four", [true, false, true, false]),
        ] {
            time(&format!("patch_indices, {name}, indices"), &mut || {
                out.clear();
                patch_indices(&shape, facing, None, &mut out);
                out.len()
            });
        }
        time("distinct_vertices", &mut || distinct_vertices(&out) as usize);
        let hole = (Vec3::new(64.0, -1000.0, -500.0), Vec3::splat(1000.0));
        time("hidden_vertices, hidden", &mut || {
            hidden_vertices(&shape, 8.0, hole)
                .iter()
                .filter(|&&h| h)
                .count()
        });
    }

    /// Every face is counter-clockwise as seen from the side it looks out
    /// of, and its corners are where the face is: a top at its height over
    /// its rectangle, a wall from its top down exactly its rise, and a skirt
    /// further on the edge. [`FarFace::corners`] is what a face *is*; the
    /// triangles a patch is drawn with are held to it above.
    #[test]
    fn a_face_winds_towards_its_normal_and_spans_what_it_says() {
        let mut next = stream(0x51DE);
        let at = |v: &FarVertex| {
            Vec3::new(
                64.0 + v.at[0] as f32 * 4.0,
                v.y(9.0),
                -128.0 + v.at[1] as f32 * 4.0,
            )
        };
        for _ in 0..2_000 {
            let face = some_face(&mut next);
            let p = face.corners().map(|v| at(&v));
            for [a, b, c] in [[0, 2, 1], [1, 2, 3]] {
                let normal = (p[b] - p[a]).cross(p[c] - p[a]);
                assert!(
                    normal.normalize().distance(face.dir.normal()) < 1e-5,
                    "{face:?}: triangle {a}{b}{c} looks along {normal}"
                );
            }
            let (lo, hi) = p.iter().fold(
                (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)),
                |(lo, hi), &v| (lo.min(v), hi.max(v)),
            );
            let x = |i: u8| 64.0 + i as f32 * 4.0;
            let z = |j: u8| -128.0 + j as f32 * 4.0;
            let depth = face.rise as f32 + if face.border { 9.0 } else { 0.0 };
            assert_eq!(
                lo,
                Vec3::new(x(face.i0), face.top as f32 - depth, z(face.j0))
            );
            assert_eq!(hi, Vec3::new(x(face.i1), face.top as f32, z(face.j1)));
        }
    }

    /// The shader's vertex steps are the ones [`PatchVertex`] and
    /// [`dense_patch`] have, line for line: a pin on its text, as a shader
    /// cannot be called from here (`golden.rs` renders it).
    #[test]
    fn the_shader_makes_the_vertices_this_module_does() {
        let wgsl = crate::haze::FAR_WGSL;
        for line in [
            "@builtin(instance_index) slot: u32,",
            "let base = slot * SLOT_WORDS;",
            // `PatchVertex::of`: a quad's own corner.
            "let cell = vertex / 4u;",
            "side = vertex % 4u;",
            "ci = cell % QUADS_U;",
            "cj = cell / QUADS_U;",
            "i = i32(ci + (side & 1u));",
            "j = i32(cj + (side >> 1u));",
            // ... and a vertex under an edge.
            "let n = vertex - CELL_VERTICES;",
            "let edge = n / EDGE_CORNERS;",
            "let k = n % EDGE_CORNERS;",
            "let before = max(k, 1u) - 1u;",
            "let after = min(k, QUADS_U - 1u);",
            "let corner = u32(i - i32(ci)) | (u32(j - i32(cj)) << 1u);",
            "let record = base + (cj * QUADS_U + ci) * CELL_WORDS;",
            // `cell_height`, and `PatchShape::of`'s feet.
            "var y = f32(i32(word0 & 0x3FFFFu) - 131072) - frame.anchor.y;",
            "foot = cells[base + EDGE_AT + n];",
            "y = f32(i32(foot & 0x3FFFFu) - 131072) - frame.anchor.y - tile.skirt;",
            // `dense_patch`'s words: the top's wear and openness, and the
            // wall this corner speaks for.
            "face_colour(DIR_TOP, cells[record + 1u]) * face_open(word0 >> 18u),",
            "let wall = cells[record + 2u + side];",
            "let dir = (wall >> 24u) & 0x7u;",
            "lit(face_colour(dir, wall) * face_open(wall >> 16u), FACE_NORMALS[dir]),",
            // The wall's colour is the first vertex's; the height that tells
            // a top from a wall goes both ways.
            "@location(1) @interpolate(flat) wall: vec4<f32>,",
            "out.top = vec4<f32>(mix(top, frame.fog_color.rgb, fog), y);",
            "let near = max(TOP_EPS, abs(in.wall.a) * TOP_EPS_OF);",
            "let on_top = abs(in.top.a - in.wall.a) < near;",
            "return vec4<f32>(select(wall, in.top.rgb, on_top), 1.0);",
        ] {
            assert!(wgsl.contains(line), "far.wgsl no longer has: {line}");
        }
        // The four edges, as `PatchVertex::of` has them: the quad, the grid
        // corner and the side spoken for.
        let edges = [
            "ci = 0u;\n            cj = after;\n            i = 0;\n            j = i32(k);\n            side = 2u;",
            "ci = QUADS_U - 1u;\n            cj = before;\n            i = QUADS;\n            j = i32(k);\n            side = 1u;",
            "ci = before;\n            cj = 0u;\n            i = i32(k);\n            j = 0;\n            side = 0u;",
            "ci = after;\n            cj = QUADS_U - 1u;\n            i = i32(k);\n            j = QUADS;\n            side = 3u;",
        ];
        let text = wgsl.replace("\r\n", "\n");
        for (edge, lines) in edges.iter().enumerate() {
            assert!(text.contains(lines), "far.wgsl's edge {edge} is not: {lines}");
        }
        // `FarDir`'s order is the shader's.
        for (dir, name) in [
            (FarDir::Top, "DIR_TOP"),
            (FarDir::PosX, "DIR_POS_X"),
            (FarDir::NegX, "DIR_NEG_X"),
            (FarDir::PosZ, "DIR_POS_Z"),
            (FarDir::NegZ, "DIR_NEG_Z"),
        ] {
            let line = format!("const {name}: u32 = {}u;", dir as u32);
            assert!(wgsl.contains(&line), "far.wgsl no longer has: {line}");
        }
        let normals: String = FarDir::ALL
            .iter()
            .map(|d| {
                let n = d.normal();
                format!("    vec3<f32>({:.1}, {:.1}, {:.1}),\n", n.x, n.y, n.z)
            })
            .collect();
        // Five lines in a row, so the line endings count: a checkout on
        // Windows has `\r\n` in the shader, and this was red there alone.
        assert!(text.contains(&normals), "FACE_NORMALS is not FarDir's order");
    }

    /// **The far terrain's face light is the voxels'** (issue #422 decision
    /// 2): `mesh.wgsl` and `far.wgsl` are both built with `face.wgsl` in
    /// front, both call its `face_brightness`, and neither has a diffuse or
    /// ambient term of its own left to drift.
    #[test]
    fn the_far_terrain_and_the_voxels_are_lit_by_one_function() {
        let face = crate::haze::FACE_WGSL;
        assert!(face.contains("fn face_brightness("));
        assert!(face.contains("let diffuse = max(dot(n, sun_dir), 0.0) * diffuse_weight;"));
        assert!(face.contains("let ambient = mix(ambient_low, ambient_high, n.y * 0.5 + 0.5);"));
        assert!(face.contains("return ambient + diffuse;"));
        let own = |wgsl: &str| wgsl.replacen(face, "", 1);
        for (name, wgsl) in [
            ("mesh.wgsl", crate::haze::MESH_WGSL),
            ("far.wgsl", crate::haze::FAR_WGSL),
        ] {
            assert!(wgsl.contains(face), "{name} is not built with face.wgsl");
            let own = own(wgsl);
            assert!(own.contains("face_brightness("), "{name} does not call it");
            for term in ["max(dot(n", "n.y * 0.5 + 0.5", "CRACK_SEAL: f32"] {
                assert!(!own.contains(term), "{name} has its own `{term}`");
            }
        }
        // The voxels' greedy quads are sealed against their T-junctions; a
        // far patch has none to seal (`patch_indices`), and moving a shared
        // corner would open what sharing it closed.
        assert!(own(crate::haze::MESH_WGSL).contains("CRACK_SEAL"));
        assert!(!own(crate::haze::FAR_WGSL).contains("CRACK_SEAL *"));
        // The terms: the voxels' are pipeline constants, the far terrain's
        // the frame's -- the same `Lighting` fields, in the same places.
        assert!(crate::haze::MESH_WGSL
            .contains("face_brightness(n, sun_dir, ambient_low, ambient_high, diffuse_weight)"));
        for term in [
            "frame.sun_dir.xyz,",
            "frame.ambient.x,",
            "frame.ambient.y,",
            "frame.sun_color.w,",
        ] {
            assert!(crate::haze::FAR_WGSL.contains(term), "far.wgsl: {term}");
        }
    }

    /// A face is the mix it carries -- of the surface block's top on a top,
    /// of its side on a wall -- and keeps as much light as it is open.
    #[test]
    fn a_face_wears_the_mix_it_carries() {
        let m = Materials {
            top: Vec3::new(0.1, 0.8, 0.1),
            side: Vec3::new(0.3, 0.5, 0.1),
            soil: Vec3::new(0.4, 0.3, 0.2),
            stone: Vec3::splat(0.5),
            soil_depth: 3.0,
        };
        let top = unit_top(3, 4, 20);
        assert_eq!(face_colour(&m, &top), m.top);
        // A top over a pit wears the pit's floor: soil, or stone.
        let floor = |mix: [u8; 2]| FarFace { mix, ..top };
        assert_eq!(face_colour(&m, &floor([0, 255])), m.soil);
        assert_eq!(face_colour(&m, &floor([0, 0])), m.stone);
        for dir in [FarDir::PosX, FarDir::NegX, FarDir::PosZ, FarDir::NegZ] {
            let wall = |mix: [u8; 2]| FarFace {
                dir,
                rise: 9,
                mix,
                ..top
            };
            assert_eq!(face_colour(&m, &wall([255, 0])), m.side);
            assert_eq!(face_colour(&m, &wall([0, 255])), m.soil);
            assert_eq!(face_colour(&m, &wall([0, 0])), m.stone);
            // A fifth surface, two fifths soil, the rest stone -- whatever
            // the wall's own height.
            let mixed = m.side * 0.2 + m.soil * 0.4 + m.stone * 0.4;
            assert!(face_colour(&m, &wall([51, 102])).distance(mixed) < 1e-6);
            let tall = FarFace {
                rise: 900,
                ..wall([51, 102])
            };
            assert!(face_colour(&m, &tall).distance(mixed) < 1e-6);
        }
        // Wide open keeps all its light; shut in keeps the floor.
        assert_eq!(face_open(&top, 0.4), 1.0);
        assert_eq!(face_open(&FarFace { open: 0, ..top }, 0.4), 0.4);
        let half = face_open(&FarFace { open: 51, ..top }, 0.4);
        assert!((half - 0.52).abs() < 1e-6, "{half}");
    }

    /// A wall on the `-x` edge beside quad `j`, hanging `rise` under `top`.
    fn edge_wall(j: u8, top: i32, rise: u32) -> FarFace {
        FarFace {
            dir: FarDir::NegX,
            i0: 0,
            j0: j,
            i1: 0,
            j1: j + 1,
            top,
            rise,
            border: true,
            mix: [0, 0],
            open: 255,
        }
    }

    #[test]
    fn a_patch_box_spans_its_ground_and_its_skirt() {
        let mut faces = Vec::new();
        // Level ground at 10 but for one quad at 16, and one wall on the
        // edge that hangs a skirt.
        for j in 0..FAR_QUADS as u8 {
            for i in 0..FAR_QUADS as u8 {
                faces.push(unit_top(i, j, if (i, j) == (5, 9) { 16 } else { 10 }));
            }
        }
        faces.push(edge_wall(0, 10, 0));
        let b = patch_box(&FarPatch {
            origin: [64, -128],
            quad: 4.0,
            faces: &faces,
            skirt: 8.0,
        });
        assert_eq!(b.min, Vec3::new(64.0, 2.0, -128.0));
        assert_eq!(b.max, Vec3::new(64.0 + 128.0, 16.0, 0.0));
    }

    /// Issue #379: a patch's record and box against a shifted anchor are the
    /// record and box of the unshifted patch against the origin -- the exact
    /// integer subtraction the anchor relies on, at an offset (2^20) where
    /// an `f32` origin would already have no fractional bits to spare.
    #[test]
    fn a_patch_against_the_shifted_anchor_is_the_patch_at_the_origin() {
        let faces = [level(10), edge_wall(3, 10, 6)];
        let shift = 1_048_576i64;
        let here = PlacedPatch::of(&FarPatch {
            origin: [64, -128],
            quad: 4.0,
            faces: &faces,
            skirt: 8.0,
        });
        let there = PlacedPatch::of(&FarPatch {
            origin: [64 + shift, -128 - shift],
            quad: 4.0,
            faces: &faces,
            skirt: 8.0,
        });
        let anchor = [shift as i32, 0, -shift as i32];
        assert_eq!(there.gpu(anchor).origin, here.gpu(anchor::ORIGIN).origin);
        let (a, b) = (there.aabb(anchor), here.aabb(anchor::ORIGIN));
        assert_eq!((a.min, a.max), (b.min, b.max));
        assert_eq!((b.min.y, b.max.y), (-4.0, 10.0), "the wall's foot and the top");
        // And the hole likewise.
        let h = hole_aabb(
            [-64 + shift as i32, 0, -64 - shift as i32],
            [80 + shift as i32, 48, 80 - shift as i32],
            anchor,
        );
        assert_eq!(h.min, Vec3::new(-64.0, 0.0, -64.0));
        assert_eq!(h.max, Vec3::new(80.0, 48.0, 80.0));

        // Up a grid step too (review finding B1): the heights are absolute,
        // so a patch 4,096 blocks higher against an anchor 4,096 higher is
        // the same box -- the anchor's y comes off the heights, as it does
        // off the hole and, in `far.wgsl`, off every vertex.
        let up = faces.map(|f| FarFace {
            top: f.top + 4096,
            ..f
        });
        let high = PlacedPatch::of(&FarPatch {
            origin: [64 + shift, -128 - shift],
            quad: 4.0,
            faces: &up,
            skirt: 8.0,
        });
        let anchor_up = [shift as i32, 4096, -shift as i32];
        assert_eq!(high.gpu(anchor_up).origin, here.gpu(anchor::ORIGIN).origin);
        let c = high.aabb(anchor_up);
        assert_eq!((c.min, c.max), (b.min, b.max));
    }

    /// When a patch's triangles are made again: when it has none, at once
    /// when the eye sees a wall they lack, and in turn -- a few a frame --
    /// when they hold walls the eye has left behind.
    #[test]
    fn a_list_is_made_again_when_the_eye_sees_a_wall_it_lacks() {
        let walls = |facing: [bool; 4]| ListFor { facing, cut: None };
        let (px, nx, both) = (
            walls([true, false, true, false]),
            walls([false, true, true, false]),
            walls([true, true, true, false]),
        );
        let mut turns = 1;
        assert!(made_again(None, px, &mut turns), "no list yet");
        assert!(!made_again(Some(px), px, &mut turns), "the list it wants");
        assert_eq!(turns, 1, "neither took a turn");
        // The eye came round: `-x` is not in it.
        assert!(made_again(Some(px), nx, &mut turns));
        assert!(made_again(Some(px), both, &mut turns));
        assert_eq!(turns, 1, "a lacking wall waits for no turn");
        // It holds a wall too many: once this frame, then it waits.
        assert!(made_again(Some(both), px, &mut turns));
        assert_eq!(turns, 0);
        assert!(!made_again(Some(both), nx, &mut turns));
        assert!(made_again(Some(px), nx, &mut turns), "still at once");
        // Cut for the voxels' box: another box, or none, is other triangles,
        // and waits for no turn either.
        let cut = |x: f32| ListFor {
            cut: Some([Vec3::new(x, 0.0, 0.0), Vec3::new(x + 64.0, 90.0, 64.0)]),
            ..both
        };
        assert!(!made_again(Some(cut(0.0)), cut(0.0), &mut turns));
        assert!(made_again(Some(cut(0.0)), cut(128.0), &mut turns));
        assert!(made_again(Some(cut(0.0)), both, &mut turns));
        assert!(made_again(Some(both), cut(0.0), &mut turns));
        assert_eq!(turns, 0);
    }

    /// A patch reaching into the voxels' box is drawn with all four walls,
    /// whatever the eye: the join moves its corners about. One clear of the
    /// box, with those that can face the eye.
    #[test]
    fn a_patch_in_the_box_keeps_all_its_walls() {
        let b = |x: f32| Aabb {
            min: Vec3::new(x, 0.0, 0.0),
            max: Vec3::new(x + 64.0, 90.0, 64.0),
        };
        let hole = Aabb {
            min: Vec3::new(-100.0, -100.0, -100.0),
            max: Vec3::new(100.0, 100.0, 100.0),
        };
        let eye = Vec3::new(-500.0, 50.0, 32.0);
        let facing = [false, true, true, true];
        assert_eq!(walls_facing(&b(300.0), eye), facing);
        assert_eq!(walls_drawn(&b(300.0), Some(&hole), eye), facing);
        assert_eq!(walls_drawn(&b(100.0), Some(&hole), eye), facing, "it only touches");
        assert_eq!(walls_drawn(&b(90.0), Some(&hole), eye), [true; 4]);
        assert_eq!(walls_drawn(&b(0.0), Some(&hole), eye), [true; 4]);
        assert_eq!(walls_drawn(&b(0.0), None, eye), facing, "no box");
        // Over the patch, every wall can face the eye.
        assert_eq!(walls_facing(&b(0.0), Vec3::new(10.0, 500.0, 10.0)), [true; 4]);
    }

    /// Patches wholly inside the voxels' hole are not drawn; the rest are,
    /// nearest first.
    #[test]
    fn patches_are_drawn_nearest_first_and_none_inside_the_hole() {
        let b = |x: f32| {
            Some(Aabb {
                min: Vec3::new(x, 0.0, 0.0),
                max: Vec3::new(x + 10.0, 10.0, 10.0),
            })
        };
        let hole = Aabb {
            min: Vec3::new(-100.0, -100.0, -100.0),
            max: Vec3::new(100.0, 100.0, 100.0),
        };
        //           inside  crosses  clear     clear     crosses
        let boxes = [b(0.0), b(95.0), b(300.0), b(150.0), b(-105.0)];
        let order = draw_order(&boxes, vec![0, 1, 2, 3, 4], Some(&hole), Vec3::ZERO);
        assert_eq!(order, vec![1, 4, 3, 2]);
        let order = draw_order(&boxes, vec![2, 0, 1], None, Vec3::ZERO);
        assert_eq!(order, vec![0, 1, 2], "no hole: everything, nearest first");
    }

    /// Where every vertex of a patch of `shape` is, in world blocks. `sink`:
    /// every vertex strictly inside the box goes to `hidden`, which is what
    /// the far terrain did until issue #424 -- the control a test below
    /// tells apart.
    fn placed_patch(
        shape: &PatchShape,
        patch: ([f32; 2], f32, f32),
        hole: (Vec3, Vec3),
        hidden: f32,
        sink: bool,
    ) -> Vec<Vec3> {
        let raw = patch_positions(shape, patch, None, 0.0);
        patch_positions(shape, patch, Some(hole), hidden)
            .into_iter()
            .zip(raw)
            .map(|(world, raw)| {
                if sink && raw.cmpgt(hole.0).all() && raw.cmplt(hole.1).all() {
                    Vec3::new(raw.x, hidden, raw.z)
                } else {
                    world
                }
            })
            .collect()
    }

    /// Rolling ground, so no two neighbours are level, as a patch whose edge
    /// walls hang `step` blocks and a skirt of 40.
    fn rolling_shape(height: &dyn Fn(i32, i32) -> i32, step: u32) -> PatchShape {
        shape_of(height, step, 40.0)
    }

    /// Every triangle of a patch that has area, whose middle is strictly
    /// inside the box and that an eye at `eye` would be shown, as its three
    /// corners.
    fn seen_inside_the_box(
        origin: [f32; 2],
        hole: (Vec3, Vec3),
        eye: Vec3,
        hidden: Option<f32>,
        sink: bool,
    ) -> Vec<[Vec3; 3]> {
        let (quad, skirt_depth) = (8.0, 40.0);
        let shape = rolling_shape(&|i, j| 60 + 9 * ((i * 3 + j * 5) % 7), 8);
        // Ground well above the floor: what an eye inside the box has
        // raised out of sight, unless the old rule's height is asked for.
        let hidden = hidden.unwrap_or_else(|| hidden_height(hole.0, hole.1, eye, 20.0));
        let p = placed_patch(&shape, (origin, quad, skirt_depth), hole, hidden, sink);
        let strictly_inside =
            |p: Vec3| p.x > hole.0.x && p.x < hole.1.x && p.z > hole.0.z && p.z < hole.1.z;
        let mut seen = Vec::new();
        // The old rule drew every triangle; this one leaves out those with
        // a hidden corner while they go above the box.
        let indices = if sink {
            indices_of(&shape, [true; 4])
        } else {
            indices_in_the_box(&shape, (origin, quad), hole, hidden)
        };
        for t in indices.chunks(3) {
            let [a, b, c] = [p[t[0] as usize], p[t[1] as usize], p[t[2] as usize]];
            // Counter-clockwise is the front (`build_far_pipeline`): this
            // normal points out of the side that is drawn.
            let normal = (b - a).cross(c - a);
            let nothing = normal.length() < 1e-3;
            let faces_away = normal.dot(eye - a) <= 0.0;
            // On the box's side or outside it: not inside. A triangle is
            // inside only if its middle is.
            let middle = (a + b + c) / 3.0;
            if nothing || faces_away || !strictly_inside(middle) {
                continue;
            }
            seen.push([a, b, c]);
        }
        seen
    }

    /// **The curtain of issue #424.** A patch that straddles a side of the
    /// voxels' box, and one that straddles a corner of it, seen by an eye
    /// inside the box -- above the ground or under it: no triangle inside the
    /// box shows the eye its front, risers and walls on the patch's edge
    /// included. The one exception is on the very corner, where the two
    /// sides' skirts meet: triangles within two quads of it and a skirt's
    /// depth of the surface, which are under the voxels' ground like the
    /// skirts themselves.
    #[test]
    fn nothing_inside_the_box_faces_an_eye_inside_it() {
        let hole = (
            Vec3::new(-1024.0, -1064.0, -1024.0),
            Vec3::new(1024.0, 984.0, 1024.0),
        );
        // (the patch's corner, what it straddles)
        let patches = [
            ([896.0, -128.0], "the +x side"),
            ([-1152.0, 0.0], "the -x side"),
            ([256.0, 896.0], "the +z side"),
            ([896.0, 896.0], "the +x +z corner"),
            ([-1152.0, -1152.0], "the -x -z corner"),
        ];
        for eye in [Vec3::new(8.0, 120.0, 8.0), Vec3::new(8.0, -40.0, 8.0)] {
            for (origin, what) in patches {
                let seen = seen_inside_the_box(origin, hole, eye, None, false);
                // Where the skirts meet on the corner, a skirt deep at most.
                let on_the_corner = |t: &[Vec3; 3]| {
                    t.iter().all(|p| {
                        (p.x.abs() - 1024.0).abs() <= 16.0
                            && (p.z.abs() - 1024.0).abs() <= 16.0
                            && p.y > 60.0 - 40.0 - 1.0
                    })
                };
                let wrong: Vec<_> = seen.iter().filter(|t| !on_the_corner(t)).collect();
                assert!(
                    wrong.is_empty(),
                    "eye {eye}, {what}: {} triangles inside the box face the eye, e.g. {:?}",
                    wrong.len(),
                    wrong[0]
                );
                // And the test can tell: sunk to the floor, as before, the
                // same patch shows the eye a wall.
                let before = seen_inside_the_box(origin, hole, eye, Some(hole.0.y - 1.0), true);
                assert!(
                    before.len() > 30,
                    "eye {eye}, {what}: the old rule showed only {} triangles, so this proves nothing",
                    before.len()
                );
            }
        }
    }

    /// **No sheet where the ground crosses the box's floor** (review of #427).
    /// A thousand blocks up, the box's floor cuts through the hills: ground
    /// under the floor is the far terrain's to draw, and stays where it is,
    /// while the vertex next to it, just above the floor, is hidden. Hidden
    /// must then mean *next to it* -- under the floor. Raised above the box
    /// instead, as an eye inside the box otherwise wants, the triangle
    /// between the two is a sheet two thousand blocks tall on the near side
    /// of every hill.
    #[test]
    fn no_sheet_where_the_ground_crosses_the_boxs_floor() {
        let (quad, skirt_depth) = (8.0, 40.0);
        // Steep ground from 60 to 420, so both floors below cut through it.
        let height = |i: i32, j: i32| 60 + 60 * ((i * 3 + j * 5) % 7);
        let shape = rolling_shape(&height, 8);
        // The tallest triangle of the ground as it is: six steps and a skirt
        // (and the step an edge wall shows).
        let bound = 6.0 * 60.0 + skirt_depth + 8.0 + 3.0 * 4.0 + 1.0 + 60.0;
        for eye_y in [1_100.0, 1_400.0] {
            let eye = Vec3::new(8.0, eye_y, 8.0);
            let hole = (
                Vec3::new(-1024.0, eye_y - 1024.0, -1024.0),
                Vec3::new(1024.0, eye_y + 1024.0, 1024.0),
            );
            // In the middle of the box, across a side of it, and on a corner.
            for origin in [[0.0, 0.0], [896.0, -128.0], [896.0, 896.0]] {
                let lowest = shape.min_max().0;
                assert!(
                    lowest < hole.0.y && hole.0.y < 420.0,
                    "the floor does not cut the ground, so this proves nothing"
                );
                let hidden = hidden_height(hole.0, hole.1, eye, lowest);
                let p = placed_patch(&shape, (origin, quad, skirt_depth), hole, hidden, false);
                let indices = indices_in_the_box(&shape, (origin, quad), hole, hidden);
                assert_eq!(
                    indices,
                    indices_of(&shape, [true; 4]),
                    "hidden corners go under the floor here, and nothing is left out"
                );
                for t in indices.chunks(3) {
                    let [a, b, c] = [p[t[0] as usize], p[t[1] as usize], p[t[2] as usize]];
                    let normal = (b - a).cross(c - a);
                    let faces_the_eye = normal.length() > 1e-3 && normal.dot(eye - a) > 0.0;
                    let tall = a.y.max(b.y).max(c.y) - a.y.min(b.y).min(c.y);
                    assert!(
                        !faces_the_eye || tall <= bound,
                        "eye at y = {eye_y}, patch at {origin:?}: a triangle {tall} blocks \
                         tall faces the eye: {a} {b} {c}"
                    );
                }
            }
        }
    }

    /// Deep inside the box nothing stands. While the hidden corners go under
    /// the floor there is only the flat sheet they make: every riser, and
    /// every wall on the patch's edge, is of no area -- its corners are the
    /// quads' own, and go where they go. And while they go above the box, for
    /// an eye inside it, their triangles are not drawn at all
    /// (`nothing_inside_the_box_faces_an_eye_inside_it` for the sides).
    #[test]
    fn a_riser_deep_inside_the_box_has_no_area() {
        let hole = (
            Vec3::new(-1024.0, -1064.0, -1024.0),
            Vec3::new(1024.0, 984.0, 1024.0),
        );
        let shape = rolling_shape(&|i, j| 60 + 9 * ((i * 3 + j * 5) % 7), 8);
        // A patch wholly in the box, away from every side.
        let patch = ([0.0, 0.0], 8.0, 40.0);
        // An eye above the box, and one in it over ground that somewhere
        // dips under the floor: under the floor.
        for (eye, lowest) in [
            (Vec3::new(8.0, 1_200.0, 8.0), 20.0),
            (Vec3::new(8.0, 120.0, 8.0), -2_000.0),
        ] {
            let hidden = hidden_height(hole.0, hole.1, eye, lowest);
            assert!(hidden < hole.0.y);
            let p = placed_patch(&shape, patch, hole, hidden, false);
            let mut flat = 0;
            for t in indices_in_the_box(&shape, (patch.0, patch.1), hole, hidden).chunks(3) {
                let [a, b, c] = [p[t[0] as usize], p[t[1] as usize], p[t[2] as usize]];
                let cross = (b - a).cross(c - a);
                if cross.length() < 1e-3 {
                    continue;
                }
                assert!(
                    cross.normalize().y.abs() > 0.999,
                    "{a} {b} {c} stands in the middle of the box"
                );
                flat += 1;
            }
            assert!(flat > 1_000, "{flat} flat triangles");
        }
        // An eye in the box, all the ground above its floor: above the box,
        // and nothing of the patch is drawn.
        for eye in [Vec3::new(8.0, 120.0, 8.0), Vec3::new(500.0, 800.0, 8.0)] {
            let hidden = hidden_height(hole.0, hole.1, eye, 20.0);
            assert!(hidden > hole.1.y);
            let indices = indices_in_the_box(&shape, (patch.0, patch.1), hole, hidden);
            assert!(indices.is_empty(), "{} indices", indices.len());
        }
    }

    /// The corners whose triangles are left out for an eye in the box are
    /// the ones the join hides, and no others: not those it folds onto the
    /// box's side, not those on the side or beyond it, not those under the
    /// box's floor.
    #[test]
    fn the_corners_left_out_are_the_ones_the_join_hides() {
        let hole = (
            Vec3::new(-1024.0, 70.0, -1024.0),
            Vec3::new(1024.0, 984.0, 1024.0),
        );
        // Across the +x side, with ground from 60 to 114: some of it under
        // the floor at 70.
        let patch = ([896.0, -128.0], 8.0, 40.0);
        let shape = rolling_shape(&|i, j| 60 + 9 * ((i * 3 + j * 5) % 7), 8);
        let hidden = hole.1.y + 1.0;
        let from = Vec3::new(patch.0[0], 0.0, patch.0[1]);
        let left_out = hidden_vertices(&shape, patch.1, (hole.0 - from, hole.1 - from));
        let raw = patch_positions(&shape, patch, None, 0.0);
        let placed = patch_positions(&shape, patch, Some(hole), hidden);
        let mut counts = [0; 4];
        for v in 0..FAR_PATCH_VERTICES {
            if shape.y(v).is_nan() {
                continue;
            }
            let inside = raw[v].cmpgt(hole.0).all() && raw[v].cmplt(hole.1).all();
            let kind = if !inside {
                assert_eq!(placed[v], raw[v], "vertex {v} is not in the box");
                0
            } else if placed[v].y == hidden {
                1
            } else {
                assert_eq!(placed[v].x, 1024.0, "vertex {v} folds onto the side");
                2
            };
            assert_eq!(left_out[v], kind == 1, "vertex {v} at {}", raw[v]);
            counts[kind] += 1;
            if raw[v].x < 1024.0 && raw[v].y <= 70.0 {
                counts[3] += 1;
            }
        }
        assert!(counts.iter().all(|&n| n > 30), "{counts:?}");
    }

    /// A quad's top is the surface block's, and the first row of quads
    /// inside the box's side folds down into a skirt on it, as it always did.
    #[test]
    fn the_first_row_of_tops_inside_the_box_folds_into_its_skirt() {
        let hole = (
            Vec3::new(-1024.0, -1064.0, -1024.0),
            Vec3::new(1024.0, 984.0, 1024.0),
        );
        // Quads of 8 from x = 896: quad 16 starts on the box's side.
        let patch = ([896.0, -128.0], 8.0, 40.0);
        let eye = Vec3::new(8.0, 120.0, 8.0);
        let hidden = hidden_height(hole.0, hole.1, eye, 20.0);
        let corners =
            |i: i32, j: i32| [(i, j, 0u8), (i + 1, j, 1), (i, j + 1, 2), (i + 1, j + 1, 3)];
        // Outside, against the side: untouched.
        for (i, j, k) in corners(16, 4) {
            assert_eq!(
                place([i, j], k, 70.0, patch, Some(hole), hidden),
                place([i, j], k, 70.0, patch, None, 0.0)
            );
        }
        // Quad 15 is the first inside. Its corners on the side stay; the two
        // a quad inside drop under them: a wall on the side, from the top
        // down a skirt's depth.
        let p = corners(15, 4).map(|(i, j, k)| place([i, j], k, 70.0, patch, Some(hole), hidden));
        for v in p {
            assert_eq!(v.x, 1024.0, "{p:?}");
        }
        let ys: Vec<f32> = p.iter().map(|v| v.y).collect();
        assert_eq!(ys, vec![30.0, 70.0, 30.0, 70.0]);
        let normal = (p[2] - p[0]).cross(p[1] - p[0]).normalize();
        assert_eq!(normal, Vec3::NEG_X, "the skirt faces into the box");
        // Deeper in: hidden, all four at the hidden height -- and the far end
        // of quad 14, whose near end is the first quad's, with them: it
        // touches no side.
        for (i, j, k) in corners(9, 4).into_iter().chain(corners(14, 4)) {
            if i == 15 {
                continue;
            }
            assert_eq!(
                place([i, j], k, 70.0, patch, Some(hole), hidden).y,
                hidden,
                "grid {i} {j}"
            );
        }
        // The near end of quad 14 is one quad inside as well, but its quad
        // does not touch the side: hidden, not folded.
        let (i, j, k) = (15, 4, 0u8);
        assert_eq!(
            place([i, j], k, 70.0, patch, Some(hole), hidden),
            Vec3::new(1024.0, 30.0, patch.0[1] + 4.0 * 8.0)
        );
        let (i, j, k) = (15, 4, 1u8);
        assert_eq!(
            place([i, j], k, 70.0, patch, Some(hole), hidden).y,
            hidden,
            "the high end of quad 14 is not on the side"
        );
    }

    /// The seam to the voxels stays closed: the first ring inside the box
    /// hangs straight under the vertex on the box's side, a skirt deep --
    /// and only the first, and only from a side this patch holds.
    #[test]
    fn the_first_ring_inside_is_a_skirt_on_the_boxs_side() {
        // 3 quads inside the low x side, far from the others.
        assert_eq!(join([11, 5], 1, [3.0, 40.0], [253.0, 216.0]), Join::Hidden);
        assert_eq!(
            join([9, 5], 1, [1.0, 40.0], [255.0, 216.0]),
            Join::Skirt([8, 5])
        );
        // The high sides step the other way.
        assert_eq!(
            join([9, 5], 0, [255.0, 216.0], [1.0, 40.0]),
            Join::Skirt([10, 5])
        );
        assert_eq!(
            join([9, 5], 0, [40.0, 255.0], [216.0, 1.0]),
            Join::Skirt([9, 6])
        );
        // On a corner, both: straight under the corner vertex.
        assert_eq!(
            join([9, 5], 3, [1.0, 1.0], [255.0, 255.0]),
            Join::Skirt([8, 4])
        );
        // A side one quad beyond this patch's edge is the next patch's to
        // skirt; the side this patch does hold still gets its own.
        assert_eq!(join([0, 5], 1, [1.0, 40.0], [255.0, 216.0]), Join::Hidden);
        assert_eq!(join([32, 5], 0, [255.0, 40.0], [1.0, 216.0]), Join::Hidden);
        assert_eq!(
            join([0, 5], 3, [1.0, 1.0], [255.0, 255.0]),
            Join::Skirt([0, 4])
        );
    }

    /// Hidden means out of the eye's sight, whichever side that is.
    #[test]
    fn hidden_vertices_go_where_the_eye_sees_their_underside() {
        let (min, max) = (
            Vec3::new(-100.0, -50.0, -100.0),
            Vec3::new(100.0, 70.0, 100.0),
        );
        // All the ground above the floor.
        let above = -10.0;
        assert_eq!(
            hidden_height(min, max, Vec3::new(0.0, -20.0, 0.0), above),
            71.0
        );
        assert_eq!(
            hidden_height(min, max, Vec3::new(0.0, 60.0, 99.0), above),
            71.0
        );
        // Above the box, or beside it: under it, as before.
        assert_eq!(
            hidden_height(min, max, Vec3::new(0.0, 120.0, 0.0), above),
            -51.0
        );
        assert_eq!(
            hidden_height(min, max, Vec3::new(150.0, 0.0, 0.0), above),
            -51.0
        );
        // Ground under the floor, or on it: under the box, next to it.
        assert_eq!(
            hidden_height(min, max, Vec3::new(0.0, -20.0, 0.0), -60.0),
            -51.0
        );
        assert_eq!(
            hidden_height(min, max, Vec3::new(0.0, -20.0, 0.0), -50.0),
            -51.0
        );
    }

    /// The shader is the rule above: the same steps, in the same order.
    ///
    /// A pin on its text, which is all that holds the skirt ring on the GPU:
    /// `golden.rs` renders that nothing inside the box is seen, and no image
    /// shows the seam's skirt on its own (a missing one is a line of sky a
    /// few pixels tall, a kilometre away).
    #[test]
    fn the_shader_joins_as_this_module_does() {
        let wgsl = crate::haze::FAR_WGSL;
        for line in [
            "if all(world > params.hole_min.xyz) && all(world < params.hole_max.xyz) {",
            "let lo = (world.xz - params.hole_min.xz) / tile.quad;",
            "let hi = (params.hole_max.xz - world.xz) / tile.quad;",
            "let step = vec2<i32>(round(select(-lo, hi, hi < lo)));",
            "let towards_x = (step.x < 0) == ((corner & 1u) != 0u);",
            "let towards_z = (step.y < 0) == ((corner & 2u) != 0u);",
            "let snap_x = abs(step.x) == 1 && towards_x && ti >= 0 && ti <= QUADS;",
            "let snap_z = abs(step.y) == 1 && towards_z && tj >= 0 && tj <= QUADS;",
            "if snap_x || snap_z {",
            "i = select(i, ti, snap_x);",
            "j = select(j, tj, snap_z);",
            // A snapped corner hangs a skirt under its own height.
            "y - tile.skirt,",
            // `hidden_height`, worked out on the CPU (`FarTerrain::prepare`).
            "world.y = params.hole_min.w;",
            // And nothing moves it after that.
            "out.clip_pos = frame.view_proj * vec4<f32>(world, 1.0);",
        ] {
            assert!(wgsl.contains(line), "far.wgsl no longer has: {line}");
        }
    }

    #[test]
    fn only_what_the_frustum_sees_is_drawn() {
        let proj = glam::Mat4::perspective_rh(60f32.to_radians(), 1.0, 0.1, 10_000.0);
        let view = glam::Mat4::look_at_rh(Vec3::ZERO, Vec3::new(0.0, 0.0, -1.0), Vec3::Y);
        let frustum = Frustum::from_view_proj(proj * view);
        let ahead = Aabb {
            min: Vec3::new(-10.0, -10.0, -110.0),
            max: Vec3::new(10.0, 10.0, -90.0),
        };
        let behind = Aabb {
            min: Vec3::new(-10.0, -10.0, 90.0),
            max: Vec3::new(10.0, 10.0, 110.0),
        };
        let boxes = vec![Some(behind), None, Some(ahead), Some(ahead)];
        assert_eq!(visible_slots(&boxes, &frustum), vec![2, 3]);
        // Issue #424: out of sight, none of it is drawn, in view or not.
        assert_eq!(
            slots_to_draw(true, &boxes, &frustum, None, Vec3::ZERO),
            vec![2, 3]
        );
        assert!(slots_to_draw(false, &boxes, &frustum, None, Vec3::ZERO).is_empty());
    }

    /// The ground that decides where hidden vertices go is the ground over
    /// the box, lowest skirt and all -- not ground a kilometre beyond it.
    #[test]
    fn the_lowest_ground_is_looked_for_over_the_box_only() {
        let b = |x: f32, low: f32| {
            Some(Aabb {
                min: Vec3::new(x, low, 0.0),
                max: Vec3::new(x + 10.0, 500.0, 10.0),
            })
        };
        let hole = Aabb {
            min: Vec3::new(-100.0, 40.0, -100.0),
            max: Vec3::new(100.0, 900.0, 100.0),
        };
        //           over it      crossing its side  beyond it     free slot
        let boxes = [b(0.0, 70.0), b(95.0, 55.0), b(300.0, -20.0), None];
        assert_eq!(lowest_over(&boxes, &hole), 55.0);
        assert_eq!(lowest_over(&boxes[2..], &hole), f32::INFINITY);
    }
}
