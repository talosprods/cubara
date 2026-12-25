//! A coarse node's faces of one plane meet without the cracks the seal
//! opened between them (issue #469, `docs/PHASE3_ARCHITECTURE.md` §9.18).
//!
//! The rasterizer closes an edge two triangles share only when both have
//! the same two corners, bit for bit. So, over seeded nodes at levels 1 to
//! 3 meshed as the game meshes them (`mesh_node`: the morph baked in), for
//! every plane of faces that one position holds at every morph factor:
//!
//! - **every shared edge is one edge**: the triangles on either side of it
//!   have the same two corners -- the same position and the same bits that
//!   move it on the GPU (the seal's corner, the morph's level and delta);
//! - **no T-junction short of main's overlap**: where a vertex lies inside
//!   another triangle's edge, it is pushed into that triangle and both ends
//!   of the edge out of it, as the mesher's own per-quad push did -- the
//!   game's variant splits every T-junction one push per vertex would leave
//!   short (`Watertight::SplitWeakened`);
//! - and with every T-junction split (`Watertight::SplitAll`), **no
//!   T-junction** at all.
//!
//! Faces the morph moves are left out, and where one touches a vertex the
//! vertex is too: two faces that move apart (the risers of two columns,
//! each moving with its own top) cannot share one vertex. That residual is
//! counted and printed, not asserted (§9.18). **At rest** (morph factor 0,
//! where the morph moves nothing: every ring but its band) the same holds
//! for every face with area, sealed by its rest corner -- but where every
//! copy at an end keeps its own push: the residual there.
//!
//! The pixels themselves are held too, on the CPU: #469's high and down
//! eyes, the level-3 nodes their holes were in, rasterized as the GPU does
//! it -- `mesh.wgsl`'s morph and seal, the projection, corners snapped to
//! 1/256 px, edges decided on the snapped corners -- show no pixel centre
//! that the surface covers and no triangle does; nor does #469's third
//! eye, a level-2 node drawn at rest (morph factor 0), where a vertex the
//! morph's faces touch is sealed one way; nor its low eye, a level-1 node
//! the band starts inside, which is not at rest and is sealed as the morph
//! wants it.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use cubara_voxel::{BlockRegistry, Face, Mesh, OreRegistry, Split, StructureRegistry, Vertex};
use cubara_world::mesh::{mesh_node, mesh_node_faces, Watertight, WATERTIGHT};
use cubara_world::node::NodeKey;
use cubara_world::{TerrainBlocks, World};

/// The seed the nodes are drawn from. Printed by every failure.
const SEED: u64 = 0x469_7a7e_0001;

fn setup() -> (World, BlockRegistry, TerrainBlocks) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let registry = BlockRegistry::load(&root.join("assets/blocks")).expect("assets/blocks");
    let structures =
        StructureRegistry::load(&root.join("assets/structures")).expect("assets/structures");
    let ores = OreRegistry::load(&root.join("assets/ores")).expect("assets/ores");
    let blocks = TerrainBlocks::from_registry(&registry)
        .with_oak(&structures, &registry)
        .with_ores(&ores, &registry);
    (
        World::over_test_land(cubara_world::DEFAULT_SEED),
        registry,
        blocks,
    )
}

/// SplitMix64.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn within(&mut self, range: i32) -> i32 {
        (self.next() % (2 * range as u64)) as i32 - range
    }
}

/// `count` nodes of `level` drawn by `rng` within 2,048 blocks of the
/// origin, each the node that holds the ground at its middle.
fn drawn_nodes(world: &World, rng: &mut Rng, level: u32, count: usize) -> Vec<NodeKey> {
    let size = 16 << level;
    (0..count)
        .map(|_| {
            let (x, z) = (rng.within(2048), rng.within(2048));
            let (nx, nz) = (x.div_euclid(size), z.div_euclid(size));
            let h = world.surface_height(nx * size + size / 2, nz * size + size / 2);
            NodeKey::new(level, [nx, h.div_euclid(size), nz])
        })
        .collect()
}

/// What moves a vertex on the GPU, beside its position: the seal's corner
/// and the morph -- its delta times its level's factor, so with no delta
/// the level moves nothing. Two copies with the same key are drawn at one
/// place.
fn key(v: Vertex) -> (u32, u32, u32, bool, bool, u32, u32, bool) {
    let (cu, cv) = v.corner();
    let delta = v.morph_delta();
    (
        v.x(),
        v.y(),
        v.z(),
        cu,
        cv,
        if delta == 0.0 { 0 } else { v.morph_level() },
        delta.to_bits(),
        v.is_latent(),
    )
}

/// The plane a face lies in, and its two in-plane coordinates of `v`.
fn plane(v: Vertex) -> ((Face, u32), [u32; 2]) {
    let d = v.face() as usize / 2;
    let p = [v.x(), v.y(), v.z()];
    ((v.face(), p[d]), [p[(d + 1) % 3], p[(d + 2) % 3]])
}

/// The two ways a node's planes are seen: **moving** -- at every morph
/// factor, the band's included: only faces the morph does not move, each
/// copy sealed by its [`Vertex::corner`] -- and **at rest**, factor 0,
/// where the morph moves nothing: every face with area (all but the latent
/// risers), each copy sealed by its [`Vertex::rest_corner`].
#[derive(Clone, Copy, Debug, PartialEq)]
enum Seen {
    Moving,
    Rest,
}

impl Seen {
    /// Whether `v` belongs to a face this view draws.
    fn takes(self, v: Vertex) -> bool {
        match self {
            Seen::Moving => v.morph_delta() == 0.0 && !v.is_latent(),
            Seen::Rest => !v.is_latent(),
        }
    }

    /// The seal corner `v` is drawn with.
    fn corner(self, v: Vertex) -> (bool, bool) {
        match self {
            Seen::Moving => v.corner(),
            Seen::Rest => v.rest_corner(),
        }
    }

    /// What two copies must share to be drawn at one place: at rest the
    /// position and the rest corner (the morph moves nothing there).
    fn key(self, v: Vertex) -> (u32, u32, u32, bool, bool, u32, u32, bool) {
        match self {
            Seen::Moving => key(v),
            Seen::Rest => {
                let (cu, cv) = v.rest_corner();
                (v.x(), v.y(), v.z(), cu, cv, 0, 0, false)
            }
        }
    }
}

/// What breaks watertightness in one node's mesh as `Seen`: T-junctions
/// (all, and those short of main's overlap), shared edges whose copies
/// differ, and (not counted against it) the residual: moving, edges at a
/// vertex the morph moves; at rest, shared edges whose copies at an end
/// each keep their own quad's push -- where the pass found no one direction
/// that keeps every T-junction there whole under the morph.
#[derive(Default, Debug)]
struct Leaks {
    t_junctions: usize,
    short: Vec<String>,
    split_copies: Vec<String>,
    moving_residual: usize,
    own_residual: usize,
}

/// A plane's edges by their two positions, unordered: the triangles' vertex
/// index pairs that have each.
type Edges = HashMap<([u32; 2], [u32; 2]), Vec<(u32, u32)>>;

fn leaks(mesh: &Mesh) -> Leaks {
    leaks_in(mesh, Seen::Moving)
}

fn leaks_in(mesh: &Mesh, seen: Seen) -> Leaks {
    let mut out = Leaks::default();
    // Per plane: its triangles (vertex indices), and where a moving or
    // flat face touches it -- a vertex there is the morph's residual. At
    // rest nothing moves, and a latent riser has no area to touch with.
    let mut tris: HashMap<(Face, u32), Vec<[u32; 3]>> = HashMap::new();
    let mut moving: HashMap<(Face, u32), Vec<[[u32; 2]; 3]>> = HashMap::new();
    for t in mesh.indices.chunks(3) {
        let vs = [0, 1, 2].map(|k| mesh.vertices[t[k] as usize]);
        let (pl, _) = plane(vs[0]);
        if vs.iter().all(|&v| seen.takes(v)) {
            tris.entry(pl).or_default().push([t[0], t[1], t[2]]);
        } else if seen == Seen::Moving {
            moving.entry(pl).or_default().push(vs.map(|v| plane(v).1));
        }
    }
    // Whether `p` is on a moving triangle of the plane (its edges, at rest).
    let on_segment = |p: [u32; 2], a: [u32; 2], b: [u32; 2]| {
        let (p, a, b) = (p.map(i64::from), a.map(i64::from), b.map(i64::from));
        let cross = (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]);
        cross == 0
            && p[0] >= a[0].min(b[0])
            && p[0] <= a[0].max(b[0])
            && p[1] >= a[1].min(b[1])
            && p[1] <= a[1].max(b[1])
    };
    for (pl, list) in &tris {
        let movers = moving.get(pl).map(Vec::as_slice).unwrap_or(&[]);
        let at = |i: u32| plane(mesh.vertices[i as usize]).1;
        // The copies at each position of the plane's fixed triangles, and
        // the positions by line.
        let mut copies: HashMap<[u32; 2], Vec<Vertex>> = HashMap::new();
        for &i in list.iter().flatten() {
            copies
                .entry(at(i))
                .or_default()
                .push(mesh.vertices[i as usize]);
        }
        let mut by_a: HashMap<u32, Vec<u32>> = HashMap::new();
        let mut by_b: HashMap<u32, Vec<u32>> = HashMap::new();
        for p in copies.keys() {
            by_a.entry(p[0]).or_default().push(p[1]);
            by_b.entry(p[1]).or_default().push(p[0]);
        }
        // The ones on a moving triangle: the morph's residual.
        let touched: HashSet<[u32; 2]> = copies
            .keys()
            .copied()
            .filter(|&p| {
                movers
                    .iter()
                    .any(|m| (0..3).any(|k| on_segment(p, m[k], m[(k + 1) % 3])))
            })
            .collect();
        // Edges by their two positions, unordered: who has them.
        let mut edges: Edges = HashMap::new();
        for t in list {
            for k in 0..3 {
                let (i, j, o) = (t[k], t[(k + 1) % 3], t[(k + 2) % 3]);
                let (a, b) = (at(i), at(j));
                if touched.contains(&a) || touched.contains(&b) {
                    out.moving_residual += 1;
                    continue;
                }
                let ends = if a < b { (a, b) } else { (b, a) };
                edges.entry(ends).or_default().push((i, j));
                // A vertex of the plane strictly inside the edge: a quad's
                // edges are along an axis (the edges inside a face are not,
                // and no other face's vertex is inside a face). `across` is
                // the axis the edge's line is constant in.
                let (across, line, lo, hi, list) = if a[0] == b[0] {
                    (0, a[0], a[1].min(b[1]), a[1].max(b[1]), by_a.get(&a[0]))
                } else if a[1] == b[1] {
                    (1, a[1], a[0].min(b[0]), a[0].max(b[0]), by_b.get(&a[1]))
                } else {
                    continue;
                };
                // Out of this triangle across the line is `+` when it lies
                // on the line's `-` side; each push read on that axis.
                let out_plus = at(o)[across] < line;
                let plus = |v: Vertex| {
                    if across == 0 {
                        seen.corner(v).0
                    } else {
                        seen.corner(v).1
                    }
                };
                let ends_out = plus(mesh.vertices[i as usize]) == out_plus
                    && plus(mesh.vertices[j as usize]) == out_plus;
                for &c in list.into_iter().flatten() {
                    let p = if across == 0 { [line, c] } else { [c, line] };
                    if c <= lo || c >= hi {
                        continue;
                    }
                    // One a moving face touches as well is the residual: its
                    // copies cannot all be one, so the pass leaves it as it
                    // was.
                    if touched.contains(&p) {
                        out.moving_residual += 1;
                        continue;
                    }
                    out.t_junctions += 1;
                    let into = copies[&p].iter().all(|&v| plus(v) != out_plus);
                    if !(into && ends_out) {
                        out.short.push(format!(
                            "{pl:?}: {p:?} inside the edge {a:?}-{b:?}, pushed into it {into}, its ends out of it {ends_out}"
                        ));
                    }
                }
            }
        }
        for ((a, b), sides) in &edges {
            if sides.len() < 2 {
                continue;
            }
            // The copies at each end, from every triangle on the edge.
            for end in [a, b] {
                let keys: Vec<_> = sides
                    .iter()
                    .flat_map(|&(i, j)| [i, j])
                    .filter(|&i| at(i) == *end)
                    .map(|i| seen.key(mesh.vertices[i as usize]))
                    .collect();
                if keys.windows(2).any(|w| w[0] != w[1]) {
                    // At rest every copy there kept its own quad's push:
                    // the residual, as main draws it.
                    if seen == Seen::Rest
                        && copies[end].iter().all(|v| v.rest_corner() == v.corner())
                    {
                        out.own_residual += 1;
                        continue;
                    }
                    out.split_copies.push(format!(
                        "{pl:?}: edge {a:?}-{b:?}, copies at {end:?} differ: {keys:?}"
                    ));
                }
            }
        }
    }
    out
}

/// Every seeded coarse node is watertight in its planes as the game draws
/// it: no shared edge in two copies, no T-junction short of main's overlap
/// -- **moving** (at every morph factor) wherever the morph does not move
/// the faces, and **at rest** (factor 0, the whole ring inside its band)
/// in every face with area, but for the residual where every copy keeps
/// its own push. Drawn with every T-junction split, no T-junction at all
/// where nothing moves. A copy turned at rest switches with its node's
/// band, as the copies the morph moves do. The game's mesh is its faces
/// drawn by this build's variant, `WATERTIGHT`.
#[test]
fn a_coarse_node_shares_every_edge_in_a_plane_whole() {
    let (world, registry, blocks) = setup();
    let snapshot = world.snapshot();
    let mut rng = Rng(SEED);
    let mut bad = Vec::new();
    let mut edges_checked = 0usize;
    for (level, count) in [(1u32, 4usize), (2, 3), (3, 2)] {
        let (mut residual, mut left) = (0, 0);
        let (mut own, mut rest_left, mut turned) = (0, 0, 0);
        for node in drawn_nodes(&world, &mut rng, level, count) {
            let layer_of = |_: &str| 0;
            let Some(game) = mesh_node(&snapshot, &registry, &layer_of, node, blocks) else {
                continue;
            };
            let faces = mesh_node_faces(&snapshot, &registry, &layer_of, node, blocks)
                .expect("the faces of a node the game draws");
            let drawn = WATERTIGHT.drawn(level, faces.mesh);
            assert!(
                game.mesh.vertices == drawn.vertices && game.mesh.indices == drawn.indices,
                "{node:?}: the game's mesh is not its faces drawn by {WATERTIGHT:?}"
            );
            let all = Watertight::SplitAll.drawn(
                level,
                mesh_node_faces(&snapshot, &registry, &layer_of, node, blocks)
                    .expect("faces")
                    .mesh,
            );
            for (name, mesh, strict) in [("the game", &game.mesh, false), ("SplitAll", &all, true)]
            {
                for seen in [Seen::Moving, Seen::Rest] {
                    edges_checked += mesh.indices.len();
                    let l = leaks_in(mesh, seen);
                    if !strict {
                        match seen {
                            Seen::Moving => {
                                residual += l.moving_residual;
                                left += l.t_junctions;
                            }
                            Seen::Rest => {
                                own += l.own_residual;
                                rest_left += l.t_junctions;
                            }
                        }
                    }
                    // At rest a T-junction on the edge of a face the morph
                    // moves is split only where its point stays on the edge.
                    let strict = strict && seen == Seen::Moving;
                    if !l.short.is_empty()
                        || !l.split_copies.is_empty()
                        || (strict && l.t_junctions > 0)
                    {
                        bad.push(format!(
                            "{node:?} ({name}, {seen:?}): {} T-junctions, {} short of main's overlap, {} shared edges whose copies differ; first: {:?} / {:?}",
                            l.t_junctions,
                            l.short.len(),
                            l.split_copies.len(),
                            l.short.first(),
                            l.split_copies.first()
                        ));
                    }
                }
                let turns: Vec<Vertex> = mesh
                    .vertices
                    .iter()
                    .copied()
                    .filter(|v| v.rest_corner() != v.corner())
                    .collect();
                if !strict {
                    turned += turns.len();
                }
                if let Some(v) = turns.iter().find(|v| v.morph_level() != level) {
                    bad.push(format!(
                        "{node:?} ({name}): a copy turned at rest switches with level {}'s band: {v:?}",
                        v.morph_level()
                    ));
                }
            }
        }
        println!(
            "level {level}: moving, {left} T-junctions left as main draws them, {residual} edges at a vertex the morph moves (residual, §9.18); at rest, {rest_left} T-junctions left, {own} shared edge ends whose copies keep their own push (residual), {turned} copies turned"
        );
        // The rest residual, pinned at this seed's count: none, at every
        // level. It is not none everywhere -- the gate's ground and hill
        // selections have 12-34 plane points per level whose copies differ
        // at rest (§9.18) -- but this seed's nodes have none, so a shared
        // edge end that keeps its own push here is a change to the drop
        // rule (`stays_on_its_edge`) to look at, not noise. A pass that
        // turned nothing would leave every edge at a vertex the morph moves
        // in it. (A share of the turned copies, the bound before, let 17-19
        // edge ends per level through, and counted edge ends against
        // copies.)
        if own != 0 {
            bad.push(format!(
                "level {level}: {own} shared edge ends at rest whose copies keep their own push (this seed has none; {turned} copies turned)"
            ));
        }
    }
    assert!(edges_checked > 0, "no node drawn (seed {SEED:#x})");
    assert!(
        bad.is_empty(),
        "coarse nodes with a crack by construction (seed {SEED:#x}):\n  {}",
        bad.join("\n  ")
    );
}

/// The test above sees each thing it counts: a mesh made by hand with a
/// T-junction as the mesher pushes it (not short), the same with both ends
/// of its long edge pushed back into the long quad (short), and two quads
/// sharing an edge with their copies pushed apart.
#[test]
fn the_check_sees_a_t_junction_short_ones_and_split_copies() {
    let v = |x, y, z| Vertex::new(x, y, z, 3, Face::PosZ, 0);
    // A quad in the plane z = 4, `[a0, a1] x [b0, b1]`, each corner pushed
    // out of it as the mesher pushes it.
    let quad = |m: &mut Mesh, a0, a1, b0, b1| {
        let s = m.vertices.len() as u32;
        // (u, v) = (x, y) for a z face.
        m.vertices.extend([
            v(a0, b0, 4).with_corner(false, false),
            v(a1, b0, 4).with_corner(true, false),
            v(a1, b1, 4).with_corner(true, true),
            v(a0, b1, 4).with_corner(false, true),
        ]);
        m.indices
            .extend_from_slice(&[s, s + 1, s + 2, s, s + 2, s + 3]);
    };
    // Two quads, one 0..2 x 0..2, one 2..4 x 0..1: the second's corner
    // (2, 1) lies inside the first's edge x = 2.
    let mut m = Mesh::default();
    quad(&mut m, 0, 2, 0, 2);
    quad(&mut m, 2, 4, 0, 1);
    let l = leaks(&m);
    assert_eq!(l.t_junctions, 1, "{l:?}");
    assert!(
        l.short.is_empty(),
        "the mesher's own push keeps the overlap: {l:?}"
    );
    // At rest the same, until both ends are turned back into the long
    // quad there: short at rest, whole while moving.
    let l = leaks_in(&m, Seen::Rest);
    assert!(l.t_junctions == 1 && l.short.is_empty(), "{l:?}");
    let mut r = Mesh {
        vertices: m.vertices.clone(),
        indices: m.indices.clone(),
        face_indices: m.face_indices,
        ..Default::default()
    };
    r.vertices[1] = r.vertices[1].with_rest_corner(false, false);
    r.vertices[2] = r.vertices[2].with_rest_corner(false, true);
    assert_eq!(leaks_in(&r, Seen::Rest).short.len(), 1);
    assert!(leaks(&r).short.is_empty());
    // Both ends of the long edge pushed back, into the long quad: short.
    m.vertices[1] = m.vertices[1].with_corner(false, false);
    m.vertices[2] = m.vertices[2].with_corner(false, true);
    let l = leaks(&m);
    assert_eq!(l.short.len(), 1, "{l:?}");
    // Two quads sharing a whole edge, each its corners pushed out of itself.
    let mut m = Mesh::default();
    quad(&mut m, 0, 2, 0, 2);
    quad(&mut m, 2, 4, 0, 2);
    let l = leaks(&m);
    assert_eq!(l.t_junctions, 0, "{l:?}");
    assert!(!l.split_copies.is_empty(), "{l:?}");
    // At rest, copies that each keep their own push are the residual; one
    // turned and still apart from the rest is a crack.
    let l = leaks_in(&m, Seen::Rest);
    assert!(l.split_copies.is_empty() && l.own_residual == 2, "{l:?}");
    let mut r = Mesh {
        vertices: m.vertices.clone(),
        indices: m.indices.clone(),
        face_indices: m.face_indices,
        ..Default::default()
    };
    // (2, 0): turned to the other quad's; (2, 2): turned, but not to it.
    r.vertices[1] = r.vertices[1].with_rest_corner(false, false);
    r.vertices[2] = r.vertices[2].with_rest_corner(true, false);
    let l = leaks_in(&r, Seen::Rest);
    assert!(l.split_copies.len() == 1 && l.own_residual == 0, "{l:?}");
    // Made watertight: neither.
    m.group_by_face();
    for split in [Split::Weakened, Split::Always] {
        let w = cubara_voxel::watertight(&m, split);
        let l = leaks(&w);
        assert!(
            l.short.is_empty() && l.split_copies.is_empty(),
            "{split:?}: {l:?}"
        );
    }
}

/// #469's high eye on the CPU: the level-3 node (3, 5, 0, 0), from the high
/// flight's eyes at t 5.5530-5.5560 s, every 0.02 ms, rasterized as the GPU
/// does it. On the mesh as the mesher made it two pixel centres fall
/// through at (704, 716) -- at the vertex (752, 24, 40) four riser quads
/// share, each copy pushed its own way; as the game draws it, none does.
#[test]
fn the_high_eyes_riser_shows_no_sky_through_it() {
    let (world, registry, blocks) = setup();
    let snapshot = world.snapshot();
    let node = NodeKey::new(3, [5, 0, 0]);
    let g = mesh_node(&snapshot, &registry, &|_: &str| 0, node, blocks).expect("ground");
    let holes = raster::holes(
        &g.mesh,
        g.origin,
        raster::HIGH,
        (704, 716, 40),
        (5.5530, 5.5560, 0.00002),
        raster::Morph::Rest,
    );
    assert!(
        holes.is_empty(),
        "pixel centres through the ground: {holes:?}"
    );
}

/// #469's down eye on the CPU: the level-3 node (3, 0, 0, 0), from the down
/// flight's eyes at t 0.893-0.907 s. On the mesher's mesh 15 pixel centres
/// fall through around (1134, 967), along the edge y = 11 two quads of the
/// +x riser plane x = 16 share, z 88 to 96; with one seal push per plane
/// vertex and no split, 6 fall through at (1135, 941) instead -- a
/// T-junction on the -z plane z = 96 whose long edge, x = 24 from y 14 to
/// 20, has both ends pushed back into its quad. As the game draws it, none.
#[test]
fn the_down_eyes_riser_shows_no_sky_through_it() {
    let (world, registry, blocks) = setup();
    let snapshot = world.snapshot();
    let node = NodeKey::new(3, [0, 0, 0]);
    let g = mesh_node(&snapshot, &registry, &|_: &str| 0, node, blocks).expect("ground");
    let holes = raster::holes(
        &g.mesh,
        g.origin,
        raster::DOWN,
        (1133, 956, 16),
        (0.893, 0.907, 0.00002),
        raster::Morph::Rest,
    );
    assert!(
        holes.is_empty(),
        "pixel centres through the ground: {holes:?}"
    );
}

/// #469's third eye on the CPU: the level-2 node (2, 10, 0, 2), from the
/// high flight's eyes at t 18.975-18.985 s, every 0.02 ms (501 eyes).
/// Level 2's band starts 416 blocks out in the morph's metric and the
/// node's vertices are 218-289 blocks away there: the node is at rest
/// (`node_at_rest`), every vertex the morph moves at factor 0, so the game
/// draws it exactly as `--no-morph` and `--transition dither` do. A pixel
/// centre falls through at (746, 961), t 18.9785 s, on the -z riser plane
/// z = 136 at (680, 24), when its copies -- one position at rest -- each
/// keep their own quad's push because faces the morph moves touch it;
/// sealed by their rest corner, none does (§9.18).
#[test]
fn the_third_eyes_riser_shows_no_sky_through_it_at_rest() {
    let (world, registry, blocks) = setup();
    let snapshot = world.snapshot();
    let node = NodeKey::new(2, [10, 0, 2]);
    let g = mesh_node(&snapshot, &registry, &|_: &str| 0, node, blocks).expect("ground");
    let eyes = (18.975, 18.985, 0.00002);
    assert_eq!(
        raster::moved(&g.mesh, g.origin, raster::HIGH, eyes).1,
        0.0,
        "every vertex the morph moves is at rest from these eyes"
    );
    let holes = raster::holes(
        &g.mesh,
        g.origin,
        raster::HIGH,
        (746, 961, 20),
        eyes,
        raster::Morph::Game,
    );
    assert!(
        holes.is_empty(),
        "pixel centres through the ground: {holes:?}"
    );
}

/// #469's low eye on the CPU: the level-1 node (1, 14, 0, -1), from the
/// low flight's eyes at t 10.639-10.641 s, every 0.02 ms. Level 1's band
/// starts 224 blocks out in the morph's metric and runs through the node:
/// at (454, 23, -12), 232 blocks out, a top face the morph sinks has its
/// corners at x 454 at factor 0 and those at x 456 past it. Sealed by the
/// rest corner wherever a vertex is at factor 0, the copy there turned in
/// toward the face's middle while the face's far side had sunk under the
/// top beside it, which no longer covered the strip it gave up: the pixel
/// centre (176, 731) fell through on 35 of these eyes -- on the GPU, a
/// pixel of sky for one frame of the gate's low flight (FLICKER 1). The
/// game seals by the rest corner only in a node at rest
/// (`cubara_world::morph::node_at_rest`); this one is not, and none does.
#[test]
fn the_low_eyes_top_shows_no_sky_through_it_where_the_band_starts() {
    let (world, registry, blocks) = setup();
    let snapshot = world.snapshot();
    let node = NodeKey::new(1, [14, 0, -1]);
    let g = mesh_node(&snapshot, &registry, &|_: &str| 0, node, blocks).expect("ground");
    let eyes = (10.639, 10.641, 0.00002);
    let (least, most) = raster::moved(&g.mesh, g.origin, raster::LOW, eyes);
    assert!(
        least == 0.0 && most > 0.0,
        "the band starts inside the node from these eyes: factors {least} to {most}"
    );
    let holes = raster::holes(
        &g.mesh,
        g.origin,
        raster::LOW,
        (176, 731, 8),
        eyes,
        raster::Morph::Game,
    );
    assert!(
        holes.is_empty(),
        "pixel centres through the ground: {holes:?}"
    );
}

/// The row a corner's tile is counted at: where it stands before the morph,
/// but for a latent riser, whose rows are the ones the morph opens.
fn tile_row(v: Vertex) -> i32 {
    v.y() as i32
        + if v.is_latent() {
            v.morph_delta().round() as i32
        } else {
            0
        }
}

/// The tile coordinate the mesher stored in a vertex before it was worked
/// out from the position (`docs/LIGHT.md` §6.2), written from the quad's own
/// extent: on a floor or ceiling along z and x from the quad's low corner;
/// on a wall to the right of someone who looks at it from outside, and down
/// from its top row. `v` is a corner of `quad` or a vertex on one of its
/// edges.
///
/// This was compared with what the vertices still stored, corner by corner
/// and for the vertices on edges, on the commit before the stored tile went
/// (the same nodes: 37,676 corners, 1,354 latent risers, 346 vertices on
/// edges, none different), so it is the old rule and not a second guess at
/// the new one.
fn tile_as_it_was(quad: &[Vertex], v: Vertex) -> (i32, i32) {
    let at = |v: Vertex| [v.x() as i32, tile_row(v), v.z() as i32];
    let lo = |k: usize| quad.iter().map(|&c| at(c)[k]).min().expect("four corners");
    let hi = |k: usize| quad.iter().map(|&c| at(c)[k]).max().expect("four corners");
    let p = at(v);
    match v.face() {
        Face::PosX => (hi(2) - p[2], hi(1) - p[1]),
        Face::NegX => (p[2] - lo(2), hi(1) - p[1]),
        Face::PosY | Face::NegY => (p[2] - lo(2), p[0] - lo(0)),
        Face::PosZ => (p[0] - lo(0), hi(1) - p[1]),
        Face::NegZ => (hi(0) - p[0], hi(1) - p[1]),
    }
}

/// Whether a quad faces the way its face says once the morph has opened it:
/// a latent riser whose foot ends at or above its top never has a front,
/// and what tile it wears is seen by nobody.
fn opens_outward(quad: &[Vertex]) -> bool {
    let at = |v: Vertex| [v.x() as i64, tile_row(v) as i64, v.z() as i64];
    let (a, b, c) = (at(quad[0]), at(quad[1]), at(quad[2]));
    let (e, f) = (
        [b[0] - a[0], b[1] - a[1], b[2] - a[2]],
        [c[0] - a[0], c[1] - a[1], c[2] - a[2]],
    );
    let n = [
        e[1] * f[2] - e[2] * f[1],
        e[2] * f[0] - e[0] * f[2],
        e[0] * f[1] - e[1] * f[0],
    ];
    let out = quad[0].face().normal();
    (0..3).map(|k| n[k] as f32 * out[k]).sum::<f32>() > 0.0
}

/// **The tile is the tile it was.** A vertex no longer stores its tile
/// coordinate: one tile is one block and the sampler repeats, so the tile
/// follows from where the vertex stands ([`Vertex::tile`], `docs/LIGHT.md`
/// §6.2). Over nodes of all four levels meshed as the game meshes them,
/// every corner of every quad and every vertex the watertight pass put on a
/// quad's edge has the tile it had while it was stored
/// ([`tile_as_it_was`]), up to one whole number of tiles a quad -- which the
/// sampler does not see. Latent risers too, whose rows are the morph's.
#[test]
fn the_tile_is_the_tile_it_was() {
    let (world, registry, blocks) = setup();
    let snapshot = world.snapshot();
    let mut rng = Rng(SEED);
    let layer_of = |_: &str| 0;
    let (mut corners, mut latent, mut never_open, mut inserted) = (0usize, 0usize, 0usize, 0usize);
    for level in 0..=3u32 {
        let mut quads = 0usize;
        for node in drawn_nodes(&world, &mut rng, level, 3) {
            let Some(game) = mesh_node(&snapshot, &registry, &layer_of, node, blocks) else {
                continue;
            };
            let mesh = &game.mesh;
            // The whole-tile shift of each quad, and the quad of each vertex.
            let mut shift: Vec<Option<(i32, i32)>> = Vec::new();
            for quad in mesh.quads() {
                if !opens_outward(quad) {
                    assert!(
                        quad[0].is_latent(),
                        "{node:?}: a quad with no front: {quad:?}"
                    );
                    never_open += 1;
                    shift.push(None);
                    continue;
                }
                let of = |v: Vertex| {
                    let (was, is) = (tile_as_it_was(quad, v), v.tile());
                    (is.0 - was.0, is.1 - was.1)
                };
                let first = of(quad[0]);
                for &v in quad {
                    assert_eq!(
                        of(v),
                        first,
                        "{node:?}: one quad's corners are not shifted alike: {quad:?}"
                    );
                }
                corners += 4;
                latent += usize::from(quad[0].is_latent());
                quads += 1;
                shift.push(Some(first));
            }
            // A vertex on an edge belongs to the quad whose triangles use it.
            let n = 4 * shift.len();
            let mut quad_of: Vec<Option<usize>> = (0..mesh.vertices.len())
                .map(|i| (i < n).then_some(i / 4))
                .collect();
            loop {
                let mut grew = false;
                for tri in mesh.indices.chunks(3) {
                    let Some(q) = tri.iter().find_map(|&i| quad_of[i as usize]) else {
                        continue;
                    };
                    for &i in tri {
                        if quad_of[i as usize].is_none() {
                            quad_of[i as usize] = Some(q);
                            grew = true;
                        }
                    }
                }
                if !grew {
                    break;
                }
            }
            for (i, &v) in mesh.vertices.iter().enumerate().skip(n) {
                let q = quad_of[i].unwrap_or_else(|| panic!("{node:?}: no triangle uses {v:?}"));
                let Some(want) = shift[q] else { continue };
                let quad = &mesh.vertices[4 * q..4 * q + 4];
                let (was, is) = (tile_as_it_was(quad, v), v.tile());
                assert_eq!(
                    (is.0 - was.0, is.1 - was.1),
                    want,
                    "{node:?}: a vertex on an edge is not shifted as its quad: {v:?}"
                );
                inserted += 1;
            }
        }
        assert!(quads > 0, "level {level}: no quad was read");
    }
    println!(
        "the_tile_is_the_tile_it_was: {corners} corners, {latent} latent risers that open, \
         {never_open} that never do, {inserted} vertices on edges"
    );
    assert!(latent > 0, "no latent riser was read");
    assert!(inserted > 0, "no vertex on an edge was read");
}

/// The GPU's rasterization, on the CPU, for one node's mesh from a flight's
/// eyes (`--bench flight --eye ... --look ...`).
mod raster {
    use cubara_voxel::{Mesh, Vertex};
    use cubara_world::morph;
    use cubara_world::node::DEFAULT_RING_SCHEDULE;

    const W: f64 = 1920.0;
    const H: f64 = 1080.0;
    /// `face.wgsl`'s `CRACK_SEAL`.
    const CRACK_SEAL: f64 = 0.00006;
    /// Subpixel steps per pixel: the rasterizer's grid.
    const SNAP: i64 = 256;

    /// A flight's start and look (`cubara::flight`): the high one, `--eye
    /// 8,400,8 --look 1,-0.35,0.3`, the down one, `--eye 8,450,8 --look
    /// 0.4,-0.8,0.2`, and the low one, `--eye 8,120,8 --look 1,-0.15,0.3`.
    pub type Flight = ([f32; 3], [f64; 3]);
    pub const HIGH: Flight = ([8.0, 400.0, 8.0], [1.0, -0.35, 0.3]);
    pub const DOWN: Flight = ([8.0, 450.0, 8.0], [0.4, -0.8, 0.2]);
    pub const LOW: Flight = ([8.0, 120.0, 8.0], [1.0, -0.15, 0.3]);

    type V3 = [f64; 3];
    fn sub(a: V3, b: V3) -> V3 {
        [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
    }
    fn dot(a: V3, b: V3) -> f64 {
        a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
    }
    fn cross(a: V3, b: V3) -> V3 {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    }
    fn unit(a: V3) -> V3 {
        let l = dot(a, a).sqrt();
        [a[0] / l, a[1] / l, a[2] / l]
    }

    /// The morph factor a vertex is drawn at.
    #[derive(Clone, Copy, Debug)]
    pub enum Morph {
        /// 0 at every vertex: what `--no-morph` and `--transition dither`
        /// draw (no `Renderer::set_morph`, every band `MORPH_NEVER`), and
        /// what the game draws at every vertex short of its level's band.
        Rest,
        /// The game's: each vertex's factor from the eye over the default
        /// rings and squash -- `morph.wgsl`'s `morph_factor`, by its CPU
        /// twin (`cubara_world::morph`).
        Game,
    }

    /// `cubara-app`'s `VERTICAL_LOD_SQUASH`, the game's.
    const SQUASH: i32 = 2;

    impl Morph {
        /// The factor `mesh.wgsl` moves vertex `v` of the node at `origin`
        /// by, seen from `eye` (in f32, as the GPU has it).
        fn of(self, origin: [i32; 3], v: Vertex, eye: [f32; 3]) -> f64 {
            match self {
                Morph::Rest => 0.0,
                Morph::Game => {
                    let level = v.morph_level();
                    let bands = morph::morph_bands(DEFAULT_RING_SCHEDULE, SQUASH);
                    let Some(band) = bands[level as usize] else {
                        return 0.0;
                    };
                    let at = [
                        origin[0] as f32 + v.x() as f32,
                        origin[1] as f32 + v.y() as f32,
                        origin[2] as f32 + v.z() as f32,
                    ];
                    // `node_floor(node_origin.y)`: the node's own floor.
                    let row = origin[1] as f32;
                    morph::morph_factor(morph::morph_metric(at, row, level, eye, SQUASH), band)
                        as f64
                }
            }
        }

        /// Whether `mesh.wgsl` seals vertex `v` of the node at `origin`
        /// toward its rest corner, seen from `eye`: its node at rest
        /// (`node_at_rest`, of the vertex's morph level -- its node's, on
        /// every copy the pass turned).
        fn at_rest(self, origin: [i32; 3], v: Vertex, eye: [f32; 3]) -> bool {
            match self {
                Morph::Rest => true,
                Morph::Game => {
                    let level = v.morph_level();
                    let bands = morph::morph_bands(DEFAULT_RING_SCHEDULE, SQUASH);
                    morph::node_at_rest(
                        origin.map(|c| c as f32),
                        level,
                        eye,
                        SQUASH,
                        bands[level as usize],
                    )
                }
            }
        }
    }

    /// `mesh.wgsl`'s corner at morph factor `f`: moved up by its delta
    /// times `f` (the surface, `on_grid`), then sealed -- out along the
    /// face's two axes by `CRACK_SEAL` of its distance, toward its rest
    /// corner in a node `at_rest` (`node_at_rest`) and its corner in any
    /// other, a latent riser's vertical push scaled by `f` (no height, no
    /// push at rest).
    fn drawn(origin: [i32; 3], v: Vertex, eye: V3, f: f64, at_rest: bool) -> (V3, V3) {
        let p = [
            origin[0] as f64 + v.x() as f64,
            origin[1] as f64 + v.y() as f64 + v.morph_delta() as f64 * f,
            origin[2] as f64 + v.z() as f64,
        ];
        let axis = v.face() as usize / 2;
        // In a node at rest the corner the pass gave every copy of the point.
        let (cu, cv) = if at_rest { v.rest_corner() } else { v.corner() };
        let mut out = [0.0; 3];
        out[(axis + 1) % 3] += if cu { 1.0 } else { -1.0 };
        out[(axis + 2) % 3] += if cv { 1.0 } else { -1.0 };
        if v.is_latent() {
            out[1] *= f;
        }
        let push = CRACK_SEAL * dot(sub(p, eye), sub(p, eye)).sqrt();
        (
            p,
            [
                p[0] + out[0] * push,
                p[1] + out[1] * push,
                p[2] + out[2] * push,
            ],
        )
    }

    /// Whether the snapped triangle `s` holds the centre of pixel `(x, y)`,
    /// a centre on an edge going to the edge's top-left side.
    fn holds(s: [(i64, i64); 3], x: i64, y: i64) -> bool {
        let c = (x * SNAP + SNAP / 2, y * SNAP + SNAP / 2);
        let area = (s[1].0 - s[0].0) * (s[2].1 - s[0].1) - (s[1].1 - s[0].1) * (s[2].0 - s[0].0);
        if area == 0 {
            return false;
        }
        let s = if area > 0 { s } else { [s[0], s[2], s[1]] };
        (0..3).all(|k| {
            let (a, b) = (s[k], s[(k + 1) % 3]);
            let e = (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0);
            e > 0 || (e == 0 && (b.1 - a.1 > 0 || (b.1 == a.1 && b.0 < a.0)))
        })
    }

    /// The ray from `o` along `d` meets triangle `t` (exact, unsealed).
    fn meets(o: V3, d: V3, t: [V3; 3]) -> bool {
        let (e1, e2) = (sub(t[1], t[0]), sub(t[2], t[0]));
        let p = cross(d, e2);
        let det = dot(e1, p);
        if det.abs() < 1e-12 {
            return false;
        }
        let s = sub(o, t[0]);
        let u = dot(s, p) / det;
        let q = cross(s, e1);
        let v = dot(d, q) / det;
        u >= 0.0 && v >= 0.0 && u + v <= 1.0 && dot(e2, q) / det > 0.0
    }

    /// `cubara::flight::eye_at`, in f32 as the flight has it.
    fn eye_at((start, look): Flight, t: f64) -> [f32; 3] {
        let f = unit(look);
        let lf = [f[0] as f32, f[1] as f32, f[2] as f32];
        [0, 1, 2].map(|k| start[k] + lf[k] * 24.0 * t as f32)
    }

    /// The smallest and the largest factor the game's morph moves any
    /// vertex of `mesh` by (one with a delta, or a latent riser's) from the
    /// flight's eyes `t0..=t1` every `dt` seconds.
    pub fn moved(
        mesh: &Mesh,
        origin: [i32; 3],
        flight: Flight,
        (t0, t1, dt): (f64, f64, f64),
    ) -> (f64, f64) {
        let steps = ((t1 - t0) / dt).round() as i64;
        let moved: Vec<Vertex> = mesh
            .vertices
            .iter()
            .copied()
            .filter(|v| v.morph_delta() != 0.0 || v.is_latent())
            .collect();
        (0..=steps)
            .flat_map(|n| {
                let eye = eye_at(flight, t0 + n as f64 * dt);
                moved.iter().map(move |&v| Morph::Game.of(origin, v, eye))
            })
            .fold((f64::MAX, 0.0), |(lo, hi), f| (lo.min(f), hi.max(f)))
    }

    /// Pixel centres within `r` of `(cx, cy)` that the node's exact surface
    /// covers and none of its sealed, snapped triangles does, from the
    /// flight's eyes `t0..=t1` every `dt` seconds: `(t, x, y)`.
    pub fn holes(
        mesh: &Mesh,
        origin: [i32; 3],
        (start, look): Flight,
        (cx, cy, r): (i64, i64, i64),
        (t0, t1, dt): (f64, f64, f64),
        morph: Morph,
    ) -> Vec<(f64, i64, i64)> {
        let f = unit(look);
        let right = unit(cross(f, [0.0, 1.0, 0.0]));
        let up = cross(right, f);
        let tan = 30f64.to_radians().tan();
        let mut out = Vec::new();
        let steps = ((t1 - t0) / dt).round() as i64;
        for n in 0..=steps {
            let t = t0 + n as f64 * dt;
            let eye32 = eye_at((start, look), t);
            let eye = eye32.map(f64::from);
            let screen = |p: V3| {
                let d = sub(p, eye);
                let z = dot(d, f);
                let x = dot(d, right) / z / (tan * W / H);
                let y = dot(d, up) / z / tan;
                (
                    ((x * 0.5 + 0.5) * W * SNAP as f64).round() as i64,
                    ((0.5 - y * 0.5) * H * SNAP as f64).round() as i64,
                    z,
                )
            };
            let window = (r + 2) * SNAP;
            let mut near = Vec::new();
            for tri in mesh.indices.chunks(3) {
                let vs = [0, 1, 2].map(|k| mesh.vertices[tri[k] as usize]);
                let at = vs.map(|v| {
                    let f = morph.of(origin, v, eye32);
                    drawn(origin, v, eye, f, morph.at_rest(origin, v, eye32))
                });
                let n = vs[0].face().normal().map(f64::from);
                if dot(n, sub(eye, at[0].0)) <= 0.0 {
                    continue; // facing away: culled
                }
                let s = at.map(|(_, sealed)| screen(sealed));
                if s.iter().any(|p| p.2 <= 0.0) {
                    continue;
                }
                let s = s.map(|p| (p.0, p.1));
                let (x0, x1) = (
                    s.iter().map(|p| p.0).min().unwrap(),
                    s.iter().map(|p| p.0).max().unwrap(),
                );
                let (y0, y1) = (
                    s.iter().map(|p| p.1).min().unwrap(),
                    s.iter().map(|p| p.1).max().unwrap(),
                );
                if x1 < cx * SNAP - window
                    || x0 > cx * SNAP + window
                    || y1 < cy * SNAP - window
                    || y0 > cy * SNAP + window
                {
                    continue;
                }
                near.push((s, at.map(|(surface, _)| surface)));
            }
            for y in cy - r..=cy + r {
                for x in cx - r..=cx + r {
                    if near.iter().any(|(s, _)| holds(*s, x, y)) {
                        continue;
                    }
                    let nx = (x as f64 + 0.5) / W * 2.0 - 1.0;
                    let ny = 1.0 - (y as f64 + 0.5) / H * 2.0;
                    let d = unit([
                        f[0] + right[0] * nx * tan * W / H + up[0] * ny * tan,
                        f[1] + right[1] * nx * tan * W / H + up[1] * ny * tan,
                        f[2] + right[2] * nx * tan * W / H + up[2] * ny * tan,
                    ]);
                    if near.iter().any(|(_, ex)| meets(eye, d, *ex)) {
                        out.push((t, x, y));
                    }
                }
            }
        }
        out
    }
}
