// What a packed vertex is to any shader that draws one (`cubara_voxel::Vertex`,
// docs/PHASE1_ARCHITECTURE.md §5.2): where it is in its node, which way its
// face looks, its tile coordinate, and the node it belongs to. Prepended to
// `mesh.wgsl` and to `water.wgsl` (`haze.rs`), so the bit layout the two read
// alike is written once (issue #341, decision 4).
//
// Only what both read is here. What the opaque mesh alone packs -- its shade,
// its corner bits, the distance morph, the parent's look (word 3) -- is read
// in `mesh.wgsl`, and a water vertex's drop and how its face runs in
// `water.wgsl`: above the node index word 2 is the one's or the other's.
struct VsIn {
    @location(0) packed0: u32,
    @location(1) packed1: u32,
    @location(2) packed2: u32,
    @location(3) packed3: u32,
};

// Indexed by the packed `face` field (3 bits) -- always one of the six axis
// directions, since greedy-meshed voxel faces never point anywhere else.
const FACE_NORMALS = array<vec3<f32>, 6>(
    vec3<f32>(1.0, 0.0, 0.0),
    vec3<f32>(-1.0, 0.0, 0.0),
    vec3<f32>(0.0, 1.0, 0.0),
    vec3<f32>(0.0, -1.0, 0.0),
    vec3<f32>(0.0, 0.0, 1.0),
    vec3<f32>(0.0, 0.0, -1.0),
);

// word 0: x:10 y:10 z:10 (and the opaque mesh's ao:2) -- the node-local
// lattice position, in blocks.
fn vertex_local_pos(in: VsIn) -> vec3<f32> {
    let x = f32(in.packed0 & 0x3FFu);
    let y = f32((in.packed0 >> 10u) & 0x3FFu);
    let z = f32((in.packed0 >> 20u) & 0x3FFu);
    return vec3<f32>(x, y, z);
}

// word 1: (the opaque mesh's tex_layer:12) face:3 u:8 v:8 (latent:1).
fn vertex_face(in: VsIn) -> u32 {
    return (in.packed1 >> 12u) & 0x7u;
}

// This corner's own tile coordinate: one tile per block across a merged quad.
fn vertex_tile(in: VsIn) -> vec2<f32> {
    let u = f32((in.packed1 >> 15u) & 0xFFu);
    let v = f32((in.packed1 >> 23u) & 0xFFu);
    return vec2<f32>(u, v);
}

// word 2: node_index:16 -- which entry of its arena's origins places it.
fn vertex_node_index(in: VsIn) -> u32 {
    return in.packed2 & 0xFFFFu;
}
