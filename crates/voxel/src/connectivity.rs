//! Which faces of a chunk can see each other through it.
//!
//! The per-node half of visibility culling (`cubara_world::visibility` is the
//! other): if no air path inside a chunk joins face A to face B, then nothing
//! entering through A can leave through B, so a line of sight that needs to
//! cannot exist. A chunk of solid rock joins nothing; a chunk of sky joins
//! everything.
//!
//! Air here means "not solid" per the registry -- the same test the mesher uses
//! to decide where faces go, so what this says can be seen through is exactly
//! what is drawn as open.

use crate::aniso::NodeChunk;
use crate::block::BlockId;
use crate::mesh::Face;
use crate::registry::BlockRegistry;
use crate::voxel::Chunk;

/// For each unordered pair of the six faces, whether air inside the chunk joins
/// them. Fifteen pairs, one bit each.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FaceLinks(u16);

const ALL_FACES: [Face; 6] = [
    Face::PosX,
    Face::NegX,
    Face::PosY,
    Face::NegY,
    Face::PosZ,
    Face::NegZ,
];

/// The bit for the pair `(a, b)`, order-free.
fn pair_bit(a: Face, b: Face) -> u16 {
    let (i, j) = {
        let (i, j) = (a as u16, b as u16);
        (i.min(j), i.max(j))
    };
    // Index of (i, j), i < j, in the upper triangle of a 6x6 matrix.
    1 << (i * (11 - i) / 2 + j - i - 1)
}

impl FaceLinks {
    /// Nothing joins anything: solid.
    pub const NONE: Self = Self(0);
    /// Everything joins everything: open.
    pub const ALL: Self = Self((1 << 15) - 1);

    /// Whether air inside joins face `a` to face `b`. A face is never "joined"
    /// to itself: leaving by the face you came in is going backwards.
    pub fn joins(self, a: Face, b: Face) -> bool {
        a != b && self.0 & pair_bit(a, b) != 0
    }

    /// The links for which `joined(a, b)` holds, asked once per pair.
    pub fn from_fn(joined: impl Fn(Face, Face) -> bool) -> Self {
        let mut links = 0u16;
        for (i, &a) in ALL_FACES.iter().enumerate() {
            for &b in &ALL_FACES[i + 1..] {
                if joined(a, b) {
                    links |= pair_bit(a, b);
                }
            }
        }
        Self(links)
    }

    /// Worked out from `chunk`'s blocks at the chunk's own resolution.
    pub fn of_chunk(chunk: &Chunk, registry: &BlockRegistry) -> Self {
        Self::of_region(chunk, registry, [0, 0, 0], Chunk::SIZE)
    }

    /// The same, for the cube of cells `size` wide starting at `min` -- its
    /// faces are that cube's faces, not the chunk's.
    pub fn of_region(
        chunk: &Chunk,
        registry: &BlockRegistry,
        min: [usize; 3],
        size: usize,
    ) -> Self {
        Self::of_region_dyn(
            |x, y, z| chunk.get(min[0] + x, min[1] + y, min[2] + z),
            registry,
            [size; 3],
        )
    }

    /// [`of_region`], for a [`NodeChunk`] (R1b, decision 6) -- `min`/`size`
    /// per axis, since a coarse node's region may not be a cube (its vertical
    /// cell count differs from its horizontal one). What
    /// `cubara_world::visibility::node_links` calls for each of a node's
    /// `GRAIN`³ sub-blocks.
    ///
    /// **Over the lattice the node is drawn on** ([`NodeChunk::mesh_dims`],
    /// read through [`NodeChunk::drawn`]): `min` and `size` are in its
    /// cells. That is the lattice meshing and border sampling read, so what
    /// this says can be seen through is what is drawn as open. A node cut
    /// off at its columns' tops (level 3, issue #423) stores rows of four
    /// blocks that are solid wherever any of the four is, and its links were
    /// first worked out on those: rock, in the one to three blocks of air
    /// above every top -- the unsafe direction for a search that must never
    /// leave out what a line of sight reaches.
    pub fn of_region_node(
        chunk: &NodeChunk,
        registry: &BlockRegistry,
        min: [usize; 3],
        size: [usize; 3],
    ) -> Self {
        Self::of_region_dyn(
            |x, y, z| chunk.drawn(min[0] + x, min[1] + y, min[2] + z),
            registry,
            size,
        )
    }

    /// Flood-fills each separate pocket of air once, over a region of
    /// `size` cells per axis sampled through `block_at` (already offset to
    /// the region's own `min`), and records every face that pocket touches;
    /// any two of those are joined. The one implementation [`of_region`] and
    /// [`of_region_node`] both reduce to (`ARCHITECTURE.md` Rule 5) -- a
    /// cubic chunk region or an anisotropic node region are the same flood
    /// fill over a different-shaped box.
    ///
    /// **A row of cells at a time**, a bit for each: a wood's crowns are air
    /// between leaves, and cell by cell every one of them was a question.
    /// (`the_links_are_those_of_a_walk_from_cell_to_cell` holds the two
    /// beside each other.)
    fn of_region_dyn(
        block_at: impl Fn(usize, usize, usize) -> BlockId,
        registry: &BlockRegistry,
        [nx, ny, nz]: [usize; 3],
    ) -> Self {
        debug_assert!((1..=64).contains(&nx), "a row of {nx} is not one number");
        let full = u64::MAX >> (64 - nx);
        // The air nobody has come by, row by row.
        let mut left: Vec<u64> = Vec::with_capacity(ny * nz);
        for (z, y) in (0..nz).flat_map(|z| (0..ny).map(move |y| (z, y))) {
            // Neighbours in a row are mostly the same block.
            let mut last = None;
            let mut row = 0;
            for x in 0..nx {
                let block = block_at(x, y, z);
                let open = match last {
                    Some((same, open)) if same == block => open,
                    _ => !registry.is_solid(block),
                };
                last = Some((block, open));
                row |= u64::from(open) << x;
            }
            left.push(row);
        }
        if left.iter().all(|&row| row == full) {
            return Self::ALL;
        }

        let mut rows: Vec<(usize, u64)> = Vec::new();
        let mut links = 0u16;
        for first in 0..left.len() {
            while left[first] != 0 {
                // One cell of a new pocket, and from there on whatever it runs into.
                rows.push((first, left[first] & left[first].wrapping_neg()));
                let mut touched = 0u8;
                while let Some((at, from)) = rows.pop() {
                    // The air of the row that hangs together with it.
                    let mut now = from & left[at];
                    loop {
                        let wider = (now | now << 1 | now >> 1) & left[at];
                        if wider == now {
                            break;
                        }
                        now = wider;
                    }
                    if now == 0 {
                        continue;
                    }
                    left[at] &= !now;
                    let (y, z) = (at % ny, at / ny);
                    touched |= (now >> (nx - 1) & 1) as u8
                        | ((now & 1) as u8) << 1
                        | ((y == ny - 1) as u8) << 2
                        | ((y == 0) as u8) << 3
                        | ((z == nz - 1) as u8) << 4
                        | ((z == 0) as u8) << 5;
                    let beside = [
                        (y > 0).then(|| at - 1),
                        (y + 1 < ny).then(|| at + 1),
                        (z > 0).then(|| at - ny),
                        (z + 1 < nz).then(|| at + ny),
                    ];
                    let beside = beside.into_iter().flatten();
                    rows.extend(
                        beside
                            .map(|at| (at, now))
                            .filter(|&(at, now)| left[at] & now != 0),
                    );
                }
                links |= Self::from_fn(|a, b| {
                    touched & (1 << a as u8) != 0 && touched & (1 << b as u8) != 0
                })
                .0;
            }
        }
        Self(links)
    }

    /// The same, a cell at a time: what the quick way is held beside.
    #[cfg(test)]
    fn cell_by_cell(
        block_at: impl Fn(usize, usize, usize) -> BlockId,
        registry: &BlockRegistry,
        size: [usize; 3],
    ) -> Self {
        let [nx, ny, nz] = size;
        let open = |x: usize, y: usize, z: usize| !registry.is_solid(block_at(x, y, z));
        let index = |x: usize, y: usize, z: usize| (z * ny + y) * nx + x;

        let mut seen = vec![false; nx * ny * nz];
        let mut stack: Vec<(usize, usize, usize)> = Vec::new();
        let mut links = 0u16;

        for z in 0..nz {
            for y in 0..ny {
                for x in 0..nx {
                    if seen[index(x, y, z)] || !open(x, y, z) {
                        continue;
                    }
                    seen[index(x, y, z)] = true;
                    stack.push((x, y, z));
                    let mut touched = 0u8;
                    while let Some((x, y, z)) = stack.pop() {
                        let (ex, ey, ez) = (nx - 1, ny - 1, nz - 1);
                        touched |= (x == ex) as u8
                            | ((x == 0) as u8) << 1
                            | ((y == ey) as u8) << 2
                            | ((y == 0) as u8) << 3
                            | ((z == ez) as u8) << 4
                            | ((z == 0) as u8) << 5;
                        let mut visit = |x: usize, y: usize, z: usize| {
                            let i = index(x, y, z);
                            if !seen[i] && open(x, y, z) {
                                seen[i] = true;
                                stack.push((x, y, z));
                            }
                        };
                        if x > 0 {
                            visit(x - 1, y, z);
                        }
                        if x < ex {
                            visit(x + 1, y, z);
                        }
                        if y > 0 {
                            visit(x, y - 1, z);
                        }
                        if y < ey {
                            visit(x, y + 1, z);
                        }
                        if z > 0 {
                            visit(x, y, z - 1);
                        }
                        if z < ez {
                            visit(x, y, z + 1);
                        }
                    }
                    for a in ALL_FACES {
                        for b in ALL_FACES {
                            if a != b
                                && touched & (1 << a as u8) != 0
                                && touched & (1 << b as u8) != 0
                            {
                                links |= pair_bit(a, b);
                            }
                        }
                    }
                }
            }
        }
        Self(links)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::{DropRule, Faces, Interact, Material, Shape};

    #[test]
    fn from_fn_sets_exactly_the_pairs_asked_for() {
        let links = FaceLinks::from_fn(|a, b| {
            matches!((a, b), (Face::PosX, Face::NegY) | (Face::NegY, Face::PosX))
        });
        for a in ALL_FACES {
            for b in ALL_FACES {
                let want = matches!((a, b), (Face::PosX, Face::NegY) | (Face::NegY, Face::PosX));
                assert_eq!(links.joins(a, b), want, "{a:?} {b:?}");
            }
        }
        assert_eq!(FaceLinks::from_fn(|_, _| true), FaceLinks::ALL);
        assert_eq!(FaceLinks::from_fn(|_, _| false), FaceLinks::NONE);
    }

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

    #[test]
    fn every_pair_has_its_own_bit() {
        let mut bits = std::collections::HashSet::new();
        for a in ALL_FACES {
            for b in ALL_FACES {
                if a != b {
                    assert_eq!(
                        pair_bit(a, b),
                        pair_bit(b, a),
                        "order matters for {a:?} {b:?}"
                    );
                    bits.insert(pair_bit(a, b));
                }
            }
        }
        assert_eq!(bits.len(), 15);
        assert_eq!(bits.iter().fold(0, |acc, b| acc | b), FaceLinks::ALL.0);
    }

    #[test]
    fn solid_rock_joins_nothing_and_open_air_joins_everything() {
        let r = registry();
        let rock = Chunk::from_fn(|_, _, _| BlockId::STONE);
        let sky = Chunk::from_fn(|_, _, _| BlockId::AIR);
        assert_eq!(FaceLinks::of_chunk(&rock, &r), FaceLinks::NONE);
        assert_eq!(FaceLinks::of_chunk(&sky, &r), FaceLinks::ALL);
    }

    /// A row at a time finds the pockets a walk from cell to cell finds: in boxes of
    /// several shapes, from nearly all rock to nearly all air, where pockets are many and
    /// crooked.
    #[test]
    fn the_links_are_those_of_a_walk_from_cell_to_cell() {
        let r = registry();
        let mut draw = 0x9E37_79B9_7F4A_7C15u64;
        let mut next = || {
            draw ^= draw << 13;
            draw ^= draw >> 7;
            draw ^= draw << 17;
            draw >> 20
        };
        let mut seen = std::collections::HashSet::new();
        for size in [[8, 8, 8], [16, 16, 16], [8, 24, 8], [1, 5, 3], [64, 2, 3]] {
            let [nx, ny, nz] = size;
            for round in 0..600u64 {
                let rock = round % 10;
                let cells: Vec<bool> = (0..nx * ny * nz).map(|_| next() % 10 < rock).collect();
                let block = |x: usize, y: usize, z: usize| match cells[(z * ny + y) * nx + x] {
                    true => BlockId::STONE,
                    false => BlockId::AIR,
                };
                let links = FaceLinks::of_region_dyn(block, &r, size);
                let walked = FaceLinks::cell_by_cell(block, &r, size);
                assert_eq!(links, walked, "{size:?}, {rock} in 10 rock");
                seen.insert(links);
            }
        }
        assert!(
            seen.len() > 200,
            "only {} answers were compared",
            seen.len()
        );
    }

    /// A straight tunnel along x joins its two ends and nothing else.
    #[test]
    fn a_tunnel_joins_only_the_faces_it_opens_onto() {
        let r = registry();
        let tunnel = Chunk::from_fn(|_, y, z| {
            if (7..9).contains(&y) && (7..9).contains(&z) {
                BlockId::AIR
            } else {
                BlockId::STONE
            }
        });
        let links = FaceLinks::of_chunk(&tunnel, &r);
        assert!(links.joins(Face::PosX, Face::NegX));
        assert!(!links.joins(Face::PosX, Face::PosY), "rock between them");
        assert!(!links.joins(Face::PosY, Face::NegY));
        assert!(
            !links.joins(Face::NegX, Face::NegX),
            "going back the way it came"
        );
    }

    /// Two pockets that do not meet: each joins its own faces, not the other's.
    #[test]
    fn separate_pockets_do_not_join_each_other() {
        let r = registry();
        let chunk = Chunk::from_fn(|x, y, _| {
            let low_left = x < 4 && y < 4; // touches -x and -y (and both z)
            let high_right = x > 11 && y > 11; // touches +x and +y
            if low_left || high_right {
                BlockId::AIR
            } else {
                BlockId::STONE
            }
        });
        let links = FaceLinks::of_chunk(&chunk, &r);
        assert!(links.joins(Face::NegX, Face::NegY));
        assert!(links.joins(Face::PosX, Face::PosY));
        assert!(!links.joins(Face::NegX, Face::PosX), "joined through rock");
        assert!(!links.joins(Face::NegY, Face::PosY), "joined through rock");
        // Both pockets run the full depth, so each joins the z faces.
        assert!(links.joins(Face::PosZ, Face::NegZ));
    }

    /// A region's faces are its own: a tunnel through one octant joins that
    /// octant's two ends, and the octant beside it, all rock, joins nothing.
    #[test]
    fn a_region_is_judged_by_its_own_faces() {
        let r = registry();
        let tunnel = Chunk::from_fn(|_, y, z| {
            if (2..4).contains(&y) && (2..4).contains(&z) {
                BlockId::AIR
            } else {
                BlockId::STONE
            }
        });
        let low = FaceLinks::of_region(&tunnel, &r, [0, 0, 0], 8);
        assert!(low.joins(Face::PosX, Face::NegX));
        assert!(!low.joins(Face::PosY, Face::NegY));
        let high = FaceLinks::of_region(&tunnel, &r, [0, 8, 0], 8);
        assert_eq!(high, FaceLinks::NONE, "rock above the tunnel");
        assert_eq!(
            FaceLinks::of_region(&tunnel, &r, [0, 0, 0], 16),
            FaceLinks::of_chunk(&tunnel, &r)
        );
    }

    /// **A node's links are those of what it draws.** A lattice of rows four
    /// blocks tall, every stored cell rock, cut off two blocks under the top
    /// of its highest row: what is drawn has two blocks of air above the
    /// ground, joining the four sides and the top, and the stored rows have
    /// none.
    #[test]
    fn a_cut_node_is_seen_through_where_it_is_drawn_open() {
        use crate::aniso::AnisoChunk;
        let r = registry();
        let stored = AnisoChunk::from_fn([16, 4, 16], [8, 4, 8], |_, _, _| BlockId::STONE);
        // The highest block of ground in every column: two under the top.
        let cut = stored.clone().with_tops(vec![13; 16 * 16]);
        let (stored, cut) = (NodeChunk::Aniso(stored), NodeChunk::Aniso(cut));
        assert_eq!(
            FaceLinks::of_region_node(&stored, &r, [0, 0, 0], stored.mesh_dims()),
            FaceLinks::NONE,
            "drawn whole, it is rock"
        );
        let links = FaceLinks::of_region_node(&cut, &r, [0, 0, 0], cut.mesh_dims());
        for (a, b) in [
            (Face::PosX, Face::NegX),
            (Face::PosZ, Face::NegZ),
            (Face::PosX, Face::PosY),
            (Face::NegZ, Face::PosY),
        ] {
            assert!(links.joins(a, b), "{a:?} and {b:?} across the air on top");
        }
        assert!(!links.joins(Face::PosY, Face::NegY), "rock under the air");
        assert!(!links.joins(Face::PosX, Face::NegY));
        // The lower half is rock, as stored and as drawn.
        assert_eq!(
            FaceLinks::of_region_node(&cut, &r, [0, 0, 0], [16, 8, 16]),
            FaceLinks::NONE
        );
    }

    /// A pocket wholly inside touches no face, so it joins nothing.
    #[test]
    fn a_sealed_pocket_joins_nothing() {
        let r = registry();
        let chunk = Chunk::from_fn(|x, y, z| {
            if (5..10).contains(&x) && (5..10).contains(&y) && (5..10).contains(&z) {
                BlockId::AIR
            } else {
                BlockId::STONE
            }
        });
        assert_eq!(FaceLinks::of_chunk(&chunk, &r), FaceLinks::NONE);
    }
}
