//! What a coarse node draws over its tops when it is drawn **late** (issue
//! #423; `docs/PHASE3_ARCHITECTURE.md` §9.25): the envelope its tops rise
//! to, and the cover pass's own copy of the corners of every top that rises.
//!
//! **Its own copy, and why.** The cover pass (`cover.wgsl`) needs three
//! things of a top face that the vertices the main pass draws cannot carry
//! beside what they carry already:
//!
//! - *how far the face rises* -- word 3 of a [`Vertex`] is the colour morph's
//!   and, since #469, the watertight pass's (`own_open`, `has_own_open`):
//!   two bits are left;
//! - *which corner of the face a vertex is* -- the corner bits of a coarse
//!   face are its seal direction once the mesh is drawn watertight
//!   ([`crate::watertight`]), which is the plane's, not the quad's;
//! - *the face whole* -- the watertight pass fans a quad whose edge it
//!   splits into more triangles, round vertices that are not corners.
//!
//! So the cover is built from the mesher's quads ([`Mesh::quads`], which a
//! watertight mesh still leads with), a corner's side read off where it
//! stands and never off its corner bits, and is drawn from its own vertices
//! and indices: 4 x 16 + 6 x 4 = **88 bytes per top that rises**, and nothing
//! per top that does not. Nothing here reads or writes a bit of the main
//! pass's vertices.

use crate::mesh::{Face, Mesh, Vertex};
use crate::registry::BlockRegistry;

/// What a coarse node's top faces rise to when the node is drawn **late**
/// (issue #423; `docs/PHASE3_ARCHITECTURE.md` §9.25): per lattice column,
/// the node-local face row (a block's top, in blocks from the node's floor)
/// of the highest column under it -- the max rule's top for the cell, which
/// no finer level draws ground above, at any morph factor. And beside it,
/// in the same rows, the two other things a late node needs of the column:
/// where the cell's own top stands, and the lowest column under it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Envelope {
    /// Lattice columns along x and z (16 for a node).
    pub n: i32,
    /// Blocks per lattice column, along x and z: the node's cell width.
    pub cell: i32,
    /// The envelope's face row per column, at `z * n + x`: over the cell's
    /// highest column.
    pub rows: Vec<i32>,
    /// The face row of the cell's **own top** per column -- the ground the
    /// sky sees there, as this level draws it. Only a face standing there
    /// rises ([`LateCover::of`]): a face under it is a cave's floor, which
    /// nothing finer stands above the *ground* of, and a node wholly under
    /// its columns' tops has none.
    pub tops: Vec<i32>,
    /// The face row over the cell's **lowest** column, per column: no finer
    /// level stands ground, or a tree, under it. How far down a late node's
    /// tree is swept (`cubara_world::mesh::NodeTree::drop`).
    pub floors: Vec<i32>,
}

impl Envelope {
    /// The envelope's face row over the lattice column `(x, z)`.
    pub fn row(&self, x: i32, z: i32) -> i32 {
        self.rows[(z * self.n + x) as usize]
    }

    /// The face row of the lattice column `(x, z)`'s own top.
    pub fn top(&self, x: i32, z: i32) -> i32 {
        self.tops[(z * self.n + x) as usize]
    }

    /// The face row over the lowest column under the lattice column `(x, z)`.
    pub fn floor(&self, x: i32, z: i32) -> i32 {
        self.floors[(z * self.n + x) as usize]
    }
}

/// One lattice column's rows of an [`Envelope`], as a coarse lattice keeps
/// them (`AnisoChunk::with_envelope`): node-local face rows -- the row above
/// a top block, in blocks from the node's floor -- narrow enough to keep
/// three per column of every coarse node resident.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ColumnRows {
    /// The cell's own top ([`Envelope::tops`]).
    pub top: i16,
    /// Its highest column ([`Envelope::rows`]).
    pub high: i16,
    /// Its lowest column ([`Envelope::floors`]).
    pub low: i16,
}

/// The largest rise a face is asked to carry, in blocks: more than the
/// world's whole height range, so a rise is never cut short in practice. A
/// larger one is stored as it (a debug build refuses it): a mesh worker
/// must not stop over it.
pub const MAX_RISE: u32 = 1023;

/// One corner of a top face that rises, as the cover pass draws it
/// (`cover.wgsl`): 16 bytes, so the arena's vertex buffer holds it beside a
/// [`Vertex`], and with a `Vertex`'s word 2, so its node index does too.
///
/// ```text
/// word 0:  x:10  y:10  z:10  ao:2                     the corner's own
/// word 1:  tex_layer:12  face:3  extent_z:8  extent_x:8
/// word 2:  node_index:16  high_z:1  high_x:1  ao_width_log2:2  morph_level:2  morph_delta:10
/// word 3:  rise:16  wall_layer:16                      the rise in whole blocks
/// ```
///
/// Words 0 and 1 are **its own layout**, not a [`Vertex`]'s: a `Vertex`
/// keeps no tile coordinate and has light where one was (`docs/LIGHT.md`
/// §6.2), while the cover needs the face's extent at every corner, so the
/// shader finds the whole face, and its walls, from any one of them. Word 0
/// is the corner's place and shade as the mesher made them. Word 2 is a
/// `Vertex`'s, written and read by its constructors: the corner's morph and
/// its shade's width, but for the two side bits -- which side of **its
/// face** the corner is on, along z and along x, read off where it stands,
/// so they are the quad's whatever the watertight pass made of the main
/// pass's corner bits. Word 3's upper half is the texture layer the walls
/// wear ([`WallLayers`]): word 1's is the top's.
#[repr(C)]
#[derive(Copy, Clone, PartialEq, Eq, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct CoverVertex {
    words: [u32; 4],
}

/// Word 0 of a [`CoverVertex`]: ten bits an axis, and the shade above them.
const POS_BITS: u32 = 10;
const POS_MASK: u32 = (1 << POS_BITS) - 1;
const AO_SHIFT: u32 = 3 * POS_BITS;
/// Word 1: the top's layer, the face (always up), and the face's extent
/// along z and along x, eight bits each.
const LAYER_MASK: u32 = 0xFFF;
const FACE_SHIFT: u32 = 12;
const EXTENT_Z_SHIFT: u32 = 15;
const EXTENT_X_SHIFT: u32 = 23;
const EXTENT_MASK: u32 = 0xFF;

impl CoverVertex {
    /// The corner `corner` of a top face spanning `extent_z` by `extent_x`
    /// blocks, on the high side of z (`high_z`) and of x (`high_x`), rising
    /// `rise` blocks on walls that wear the texture layer `wall`.
    fn new(corner: Vertex, extent: (u32, u32), high: (bool, bool), rise: u32, wall: u32) -> Self {
        debug_assert!(rise <= MAX_RISE, "a rise of {rise} blocks does not fit");
        debug_assert!(wall <= 0xFFFF, "layer {wall} does not fit");
        debug_assert!(
            extent.0 <= EXTENT_MASK && extent.1 <= EXTENT_MASK,
            "a face of {extent:?} blocks does not fit"
        );
        let word0 = corner.x()
            | (corner.y() << POS_BITS)
            | (corner.z() << (2 * POS_BITS))
            | (corner.ao() << AO_SHIFT);
        let word1 = corner.tex_layer()
            | ((Face::PosY as u32) << FACE_SHIFT)
            | (extent.0 << EXTENT_Z_SHIFT)
            | (extent.1 << EXTENT_X_SHIFT);
        // Word 2 through `Vertex`'s own constructors, so its layout is
        // written in one place.
        let [_, _, word2, _]: [u32; 4] = bytemuck::cast(
            Vertex::new(0, 0, 0, 0, Face::PosY, 0)
                .with_corner(high.0, high.1)
                .with_ao_width(corner.ao_width_log2())
                .with_morph(corner.morph_level(), corner.morph_delta()),
        );
        Self {
            words: [word0, word1, word2, rise.min(MAX_RISE) | (wall << 16)],
        }
    }

    /// Word 2 read as the [`Vertex`] word it is laid out as; the other
    /// three words of what this returns say nothing.
    fn word2(self) -> Vertex {
        bytemuck::cast([0, 0, self.words[2], 0])
    }

    /// Returns a copy with its arena node index set, as
    /// [`Vertex::with_node_index`]: the cover reads its node's origin and
    /// how late it stands by the same slot.
    pub fn with_node_index(self, node_index: u32) -> Self {
        let [_, _, word2, _]: [u32; 4] = bytemuck::cast(self.word2().with_node_index(node_index));
        let mut words = self.words;
        words[2] = word2;
        Self { words }
    }

    /// The node index [`with_node_index`](Self::with_node_index) set.
    pub fn node_index(self) -> u32 {
        self.word2().node_index()
    }

    /// How far the face rises when its node stands wholly late, in blocks.
    pub fn rise(self) -> u32 {
        self.words[3] & 0xFFFF
    }

    /// The texture layer the walls under the raised face wear.
    pub fn wall_layer(self) -> u32 {
        self.words[3] >> 16
    }

    /// The corner's node-local place: `(x, y, z)`.
    pub fn position(self) -> (u32, u32, u32) {
        let w = self.words[0];
        (
            w & POS_MASK,
            (w >> POS_BITS) & POS_MASK,
            (w >> (2 * POS_BITS)) & POS_MASK,
        )
    }

    /// The face's extent in blocks: `(along z, along x)`.
    pub fn extent(self) -> (u32, u32) {
        let w = self.words[1];
        (
            (w >> EXTENT_Z_SHIFT) & EXTENT_MASK,
            (w >> EXTENT_X_SHIFT) & EXTENT_MASK,
        )
    }

    /// Which side of its face this corner is on: `(high along z, high along x)`.
    pub fn high(self) -> (bool, bool) {
        self.word2().corner()
    }

    /// The corner's baked shade, texture layer and morph, as the mesher
    /// made them: `(ao, ao_width_log2, tex_layer, morph_level, morph_delta)`.
    pub fn shading(self) -> (u32, u32, u32, u32, f32) {
        let v = self.word2();
        (
            self.words[0] >> AO_SHIFT,
            v.ao_width_log2(),
            self.words[1] & LAYER_MASK,
            v.morph_level(),
            v.morph_delta(),
        )
    }
}

/// **What a wall under each top wears**: the sides of the block whose top it
/// is, as texture layers.
///
/// The cover raises a late node's tops on walls of its own. What replaces
/// the node shows ground there that steps up in risers, and a riser wears
/// its block's side -- soil under a rim of grass -- not its top. Walls that
/// wore the top turned every hillside drawn late a flat bright green, until
/// the finer nodes landed.
///
/// Read by the top's layer, which is all a mesh keeps of its block. Two
/// blocks that share a top and not their sides would share the first one's
/// wall; a top no block has is its own.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WallLayers(Vec<(u32, u32)>);

impl WallLayers {
    /// Every block of `registry` that has a top, in the layers the mesh is
    /// built with.
    pub fn of(registry: &BlockRegistry, layer_of: &dyn Fn(&str) -> u32) -> Self {
        let mut layers: Vec<(u32, u32)> = Vec::new();
        for id in registry.ids() {
            let face = |face| registry.texture_for_face(id, face).map(layer_of);
            if let (Some(top), Some(side)) = (face(Face::PosY), face(Face::PosX)) {
                if layers.iter().all(|&(t, _)| t != top) {
                    layers.push((top, side));
                }
            }
        }
        Self(layers)
    }

    /// The layer a wall under a top of layer `top` wears.
    pub fn under(&self, top: u32) -> u32 {
        self.0
            .iter()
            .find(|&&(t, _)| t == top)
            .map_or(top, |&(_, side)| side)
    }
}

/// **The cover pass's own geometry for one node**: every top face that
/// rises when the node is drawn late, as four [`CoverVertex`] and six
/// indices each (two triangles). Empty for a node none of whose tops rise,
/// and for every level-0 node, which nothing finer replaces.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LateCover {
    pub vertices: Vec<CoverVertex>,
    /// Indices into `vertices`: `0, 1, 2, 2, 3, 0` per top, in order.
    pub indices: Vec<u32>,
}

impl LateCover {
    /// The cover of `mesh` under `envelope`: for every top face
    /// ([`Face::PosY`]) of the mesher's quads, how far it rises -- to the
    /// highest envelope row over the lattice columns **whose top it is**,
    /// less its own row; the max over those cells of a merged face, so none
    /// under it is left short -- and, where that is over 0, a copy of its
    /// corners.
    ///
    /// **Only a column's own top rises** ([`Envelope::tops`]; the review of
    /// 2026-12-09 on #484). The envelope is the highest *ground* of the
    /// cell, and what stands finer ground above a coarse cell is its top.
    /// A face under its column's top is a cave's floor: raised toward the
    /// surface's envelope it never showed sky, but it cost its 88 bytes and
    /// its share of the pass, and at full rise it stood in the surface --
    /// over the raised top beside it where the two cells' highest columns
    /// differ. A face at or over its column's top rises; over a merged
    /// face's cells, the ones it is the top of decide how far.
    ///
    /// **Splits do not matter.** The quads are read as [`Mesh::quads`] gives
    /// them -- the mesher's four corners each, which a watertight mesh
    /// ([`crate::watertight`]) still leads with -- never six indices at a
    /// time, and a corner's side is where it stands in its quad, never its
    /// corner bits, which are a seal direction once the mesh is watertight.
    /// So the cover of a mesh and of the watertight mesh drawn of it are the
    /// same (`the_cover_of_a_split_quad_is_the_whole_quads`).
    ///
    /// The walls under a raised top wear `walls`' layer for it.
    pub fn of(mesh: &Mesh, envelope: &Envelope, walls: &WallLayers) -> Self {
        let span = |lo: u32, hi: u32| {
            let first = lo as i32 / envelope.cell;
            let last = (hi as i32 + envelope.cell - 1) / envelope.cell;
            first.clamp(0, envelope.n)..last.clamp(0, envelope.n)
        };
        let mut cover = Self::default();
        for quad in mesh.quads() {
            if quad.len() != 4 || quad[0].face() != Face::PosY {
                continue;
            }
            let ends = |f: fn(Vertex) -> u32| {
                quad.iter()
                    .fold((u32::MAX, 0), |(a, b), &v| (a.min(f(v)), b.max(f(v))))
            };
            let ((x0, x1), (z0, z1)) = (ends(Vertex::x), ends(Vertex::z));
            let row = quad[0].y() as i32;
            let high = span(z0, z1)
                .flat_map(|z| span(x0, x1).map(move |x| (x, z)))
                .filter(|&(x, z)| row >= envelope.top(x, z))
                .map(|(x, z)| envelope.row(x, z))
                .max()
                .unwrap_or(row);
            let rise = (high - row).max(0) as u32;
            if rise == 0 {
                continue;
            }
            // The four corners round the face from its low corner, each
            // found by where it stands: (low z, low x), (high z, low x),
            // (high z, high x), (low z, high x).
            let base = cover.vertices.len() as u32;
            let before = cover.vertices.len();
            for (high_z, high_x) in [(false, false), (true, false), (true, true), (false, true)] {
                let (x, z) = (if high_x { x1 } else { x0 }, if high_z { z1 } else { z0 });
                if let Some(&corner) = quad.iter().find(|v| v.x() == x && v.z() == z) {
                    cover.vertices.push(CoverVertex::new(
                        corner,
                        (z1 - z0, x1 - x0),
                        (high_z, high_x),
                        rise,
                        walls.under(corner.tex_layer()),
                    ));
                }
            }
            if cover.vertices.len() != before + 4 {
                // Not a rectangle of four corners: nothing the mesher makes.
                debug_assert!(false, "a top face without its four corners");
                cover.vertices.truncate(before);
                continue;
            }
            cover
                .indices
                .extend([0, 1, 2, 2, 3, 0].map(|i: u32| base + i));
        }
        cover
    }

    /// Whether no top rises: nothing to upload, nothing to draw.
    pub fn is_empty(&self) -> bool {
        self.vertices.is_empty()
    }

    /// How many tops rise.
    pub fn tops(&self) -> usize {
        self.vertices.len() / 4
    }

    /// The most any top rises, in blocks: how far up a late node's culling
    /// box grows. 0 for an empty cover.
    pub fn max_rise(&self) -> u32 {
        self.vertices.iter().map(|v| v.rise()).max().unwrap_or(0)
    }

    /// What the cover costs in the arena, in bytes: 88 per top that rises.
    pub fn bytes(&self) -> u64 {
        (std::mem::size_of_val(self.vertices.as_slice())
            + std::mem::size_of_val(self.indices.as_slice())) as u64
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::watertight::{watertight, Split};

    #[test]
    fn a_cover_vertex_is_16_bytes_and_a_rising_top_88() {
        assert_eq!(std::mem::size_of::<CoverVertex>(), 16);
        assert_eq!(
            std::mem::size_of::<CoverVertex>(),
            std::mem::size_of::<Vertex>(),
            "the arena's vertex buffer holds both"
        );
        let cover = LateCover {
            vertices: vec![bytemuck::Zeroable::zeroed(); 4],
            indices: vec![0; 6],
        };
        assert_eq!(cover.bytes(), 88);
    }

    /// A cover vertex carries its corner's place, shade and morph, its
    /// face's extent, its side and its rise, takes a node index as a
    /// [`Vertex`] does (the same bits, so one shader constant reads both),
    /// and leaves behind whatever the main pass keeps in word 3 -- and the
    /// light a `Vertex` has where the cover's words 0 and 1 have their own
    /// fields (`docs/LIGHT.md` §6.2): the bits `cover.wgsl` reads are these,
    /// whatever a `Vertex` becomes.
    #[test]
    fn a_cover_vertex_carries_its_corner_and_its_rise() {
        let corner = Vertex::new(16, 7, 32, 2, Face::PosY, 9)
            .with_corner(true, true)
            .with_ao_width(3)
            .with_morph(1, -1.5)
            .with_sky(3, 7)
            .with_block_light(9, true)
            .with_parent(4095, 1.0)
            .with_own_openness(0.5);
        for rise in [1, 8, 300, MAX_RISE] {
            for high in [(false, false), (true, false), (false, true), (true, true)] {
                let v = CoverVertex::new(corner, (12, 20), high, rise, 4000 + rise);
                assert_eq!(v.rise(), rise);
                assert_eq!(v.wall_layer(), 4000 + rise, "its walls', not the top's");
                assert_eq!(v.position(), (16, 7, 32));
                assert_eq!(v.extent(), (12, 20));
                assert_eq!(v.high(), high, "its side, not the corner's bits");
                assert_eq!(v.shading(), (2, 3, 9, 1, -1.5));
                let words: [u32; 4] = bytemuck::cast(v);
                assert_eq!(
                    words[0],
                    16 | (7 << 10) | (32 << 20) | (2 << 30),
                    "word 0: x:10 y:10 z:10 ao:2"
                );
                assert_eq!(
                    words[1],
                    9 | (2 << 12) | (12 << 15) | (20 << 23),
                    "word 1: tex_layer:12 face:3 extent_z:8 extent_x:8"
                );
                let stamped = v.with_node_index(0xBEEF);
                assert_eq!(stamped.node_index(), 0xBEEF);
                assert_eq!(
                    stamped.node_index(),
                    corner.with_node_index(0xBEEF).node_index()
                );
                assert_eq!(
                    (
                        stamped.rise(),
                        stamped.wall_layer(),
                        stamped.position(),
                        stamped.extent(),
                        stamped.high()
                    ),
                    (rise, 4000 + rise, (16, 7, 32), (12, 20), high),
                    "the node index moves nothing else"
                );
            }
        }
    }

    /// **The walls under a raised top are the block's sides, not its top**:
    /// with the game's own blocks, a grass top stands on grass sides (soil
    /// under a rim of grass, what every riser of the finer nodes shows) and
    /// a stone top on stone.
    #[test]
    fn a_raised_tops_walls_are_its_blocks_sides() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/blocks");
        let registry = BlockRegistry::load(&root).expect("assets/blocks");
        let names: Vec<String> = registry
            .texture_names()
            .iter()
            .map(|n| n.to_string())
            .collect();
        let layer_of = |name: &str| names.iter().position(|n| n == name).unwrap() as u32;
        let walls = WallLayers::of(&registry, &layer_of);
        let grass = registry.id_of("cubara:grass").expect("grass");
        let layer = |face| layer_of(registry.texture_for_face(grass, face).unwrap());
        let (top, side) = (layer(Face::PosY), layer(Face::PosX));
        assert_ne!(
            top, side,
            "grass has sides of its own: the case this is about"
        );
        assert_eq!(walls.under(top), side);
        for id in registry.ids() {
            let name = |face| registry.texture_for_face(id, face);
            let (Some(top), Some(side)) = (name(Face::PosY), name(Face::NegZ)) else {
                continue;
            };
            assert_eq!(
                walls.under(layer_of(top)),
                layer_of(side),
                "a block with the top {top:?} shares it with one that has other sides"
            );
        }
        assert_eq!(
            walls.under(9_999),
            9_999,
            "a top no block has is its own wall"
        );

        // And it reaches every corner the cover keeps, beside the top's own.
        let (m, envelope) = a_t_of_tops();
        let cover = LateCover::of(&m, &envelope, &WallLayers(vec![(3, 7)]));
        assert!(!cover.is_empty());
        for v in &cover.vertices {
            assert_eq!((v.shading().2, v.wall_layer()), (3, 7));
        }
    }

    /// A top face's quad over `[x0, x1] x [z0, z1]` at row `y`, as the
    /// greedy mesher pushes one: four vertices, six indices, `ao` per
    /// corner in the order pushed.
    fn top(m: &mut Mesh, [x0, x1, z0, z1]: [u32; 4], y: u32, ao: [u32; 4]) {
        let s = m.vertices.len() as u32;
        let corner = |x, z, k: usize, u_max, v_max| {
            Vertex::new(x, y, z, ao[k], Face::PosY, 3).with_corner(u_max, v_max)
        };
        m.vertices.extend([
            corner(x0, z0, 0, false, false),
            corner(x0, z1, 1, true, false),
            corner(x1, z1, 2, true, true),
            corner(x1, z0, 3, false, true),
        ]);
        m.indices
            .extend_from_slice(&[s, s + 1, s + 2, s, s + 2, s + 3]);
    }

    /// Three tops in one plane (row 5), cells 4 blocks wide: `A` over x
    /// 0..8, z 0..8, and beside its x = 8 edge `B` over z 0..4 and `C` over
    /// z 4..8 -- whose shared corner (8, 4) lies inside `A`'s edge, a
    /// T-junction the watertight pass splits. And the envelope: 3 blocks
    /// over the plane under part of `A`, 2 under `C`, the plane under `B`.
    fn a_t_of_tops() -> (Mesh, Envelope) {
        let mut m = Mesh::default();
        top(&mut m, [0, 8, 0, 8], 5, [0, 1, 2, 3]);
        top(&mut m, [8, 16, 0, 4], 5, [3; 4]);
        top(&mut m, [8, 16, 4, 8], 5, [3, 2, 1, 0]);
        m.group_by_face();
        let mut rows = vec![5; 16];
        rows[4 + 1] = 8; // column (1, 1): under A
        rows[4 + 2] = 7; // column (2, 1): under C
        rows[4 + 3] = 4; // column (3, 1): under C, below the plane
        (
            m,
            Envelope {
                n: 4,
                cell: 4,
                rows,
                // The plane is every column's own top.
                tops: vec![5; 16],
                floors: vec![5; 16],
            },
        )
    }

    /// What a cover holds, per top: its low corner, its extent and its
    /// rise, and per corner (in the cover's order) its place, side and AO.
    type TopOf = ((u32, u32, u32), (u32, u32), u32, Vec<CornerOf>);
    type CornerOf = ((u32, u32, u32), (bool, bool), u32);

    fn tops_of(cover: &LateCover) -> Vec<TopOf> {
        cover
            .vertices
            .chunks(4)
            .map(|q| {
                (
                    q[0].position(),
                    q[0].extent(),
                    q[0].rise(),
                    q.iter()
                        .map(|v| (v.position(), v.high(), v.shading().0))
                        .collect(),
                )
            })
            .collect()
    }

    /// A top rises to the highest envelope row over the cells it covers
    /// (the merged face's highest, not its first), a top that does not rise
    /// has no cover, and each corner of one that does is the quad's own:
    /// its place, its shade, the side it stands on, the face's extent.
    #[test]
    fn a_cover_is_the_tops_that_rise_each_by_its_own_corners() {
        let (m, envelope) = a_t_of_tops();
        let cover = LateCover::of(&m, &envelope, &WallLayers::default());
        assert_eq!(cover.tops(), 2, "A and C rise, B does not");
        assert_eq!(cover.max_rise(), 3);
        assert_eq!(cover.indices, [0, 1, 2, 2, 3, 0, 4, 5, 6, 6, 7, 4]);
        assert_eq!(
            tops_of(&cover),
            vec![
                (
                    (0, 5, 0),
                    (8, 8),
                    3,
                    vec![
                        ((0, 5, 0), (false, false), 0),
                        ((0, 5, 8), (true, false), 1),
                        ((8, 5, 8), (true, true), 2),
                        ((8, 5, 0), (false, true), 3),
                    ]
                ),
                (
                    (8, 5, 4),
                    (4, 8),
                    2,
                    vec![
                        ((8, 5, 4), (false, false), 3),
                        ((8, 5, 8), (true, false), 2),
                        ((16, 5, 8), (true, true), 1),
                        ((16, 5, 4), (false, true), 0),
                    ]
                ),
            ]
        );
    }

    /// **Only a column's own top rises** (the review of 2026-12-09): the
    /// same three tops, with the ground's top two rows over the plane under
    /// `A`'s high column and under all of `C` -- so `C` is a cave's floor,
    /// and `A` is the top of three of its four cells. `C` has no cover,
    /// however high its columns' envelope; `A` rises to the highest envelope
    /// row among the cells it is the top of, which is no longer its highest
    /// one. Goes red with every top face raised as before (`C` back, `A` at
    /// 3), and with a face raised only where it is the top of all its cells
    /// (`A` gone).
    #[test]
    fn only_a_columns_own_top_rises() {
        let (m, mut envelope) = a_t_of_tops();
        // Columns (2, 1) and (3, 1) are C's; (1, 1) is A's high one, and
        // (0, 0) another of A's, its envelope one row over the plane.
        for at in [4 + 1, 4 + 2, 4 + 3] {
            envelope.tops[at] = 7;
        }
        envelope.rows[4 + 1] = 9;
        envelope.rows[4 + 2] = 9;
        envelope.rows[4 + 3] = 9;
        envelope.rows[0] = 6;
        let cover = LateCover::of(&m, &envelope, &WallLayers::default());
        assert_eq!(
            tops_of(&cover)
                .iter()
                .map(|t| (t.0, t.1, t.2))
                .collect::<Vec<_>>(),
            vec![((0, 5, 0), (8, 8), 1)],
            "A alone, by the one cell it is the top of that stands higher"
        );
        // A face over its column's top rises as one standing on it does: it
        // is the ground the sky sees there, wherever the rule put the top.
        for at in 0..16 {
            envelope.tops[at] = 3;
        }
        assert_eq!(
            tops_of(&LateCover::of(&m, &envelope, &WallLayers::default()))
                .iter()
                .map(|t| (t.0, t.2))
                .collect::<Vec<_>>(),
            vec![((0, 5, 0), 4), ((8, 5, 4), 4)],
            "A and C, each to its highest cell (B's columns stand no higher)"
        );
    }

    /// **Collision 3 of #484's parking note, pinned**: the watertight pass
    /// splits `A`'s edge at the T-junction -- a vertex that is no corner,
    /// three triangles where there were two, and corner bits that are now
    /// the plane's seal direction -- and the cover of the watertight mesh is
    /// still the cover of the whole quads. Goes red if the cover is read six
    /// indices at a time, or a corner's side off its corner bits.
    #[test]
    fn the_cover_of_a_split_quad_is_the_whole_quads() {
        let (m, envelope) = a_t_of_tops();
        let w = watertight(&m, Split::Always);
        // The fixture shows the hazard: the split is there, and it changed
        // both things a cover built off the drawn mesh would trip on.
        assert!(
            w.vertices.iter().any(|v| v.is_inserted()),
            "the T-junction is split"
        );
        assert!(w.indices.len() > m.indices.len(), "into more triangles");
        assert!(
            m.quads()
                .zip(w.quads())
                .any(|(a, b)| a.iter().zip(b).any(|(a, b)| a.corner() != b.corner())),
            "and a corner's bits are no longer its side of the quad"
        );
        let whole = LateCover::of(&m, &envelope, &WallLayers::default());
        assert_eq!(LateCover::of(&w, &envelope, &WallLayers::default()), whole);
        assert_eq!(whole.tops(), 2);
        // Every cover corner stands on a corner of its whole quad, never on
        // the point the split put on `A`'s edge.
        for v in &whole.vertices {
            let (x, _, z) = v.position();
            assert!(
                (x, z) != (8, 4) || v.extent() == (4, 8),
                "(8, 4) is a corner of C only"
            );
        }
    }
}
