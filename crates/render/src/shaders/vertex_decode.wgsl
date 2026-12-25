// What a packed vertex is to any shader that draws one (`cubara_voxel::Vertex`,
// docs/PHASE1_ARCHITECTURE.md §5.2, docs/LIGHT.md §6.2): where it is in its
// node, which way its face looks, the tile that follows from those two, and
// the node it belongs to. Prepended to `mesh.wgsl` and to `water.wgsl`
// (`haze.rs`), so the bit layout the two read alike is written once (issue
// #341, decision 4).
//
// Only what both read is here. What the opaque mesh alone packs -- its shade,
// its latent bit, its corner bits, the distance morph, the parent's look
// (word 3) -- is read in `mesh.wgsl`, and a water vertex's drop and how its
// face runs in `water.wgsl`: above the node index word 2 is the one's or the
// other's.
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

// word 0: x:8 y:8 z:8 (sky:4 parent_sky:4, the light) -- the node-local
// lattice position, in blocks: 0 to 128, a level-3 node's width.
fn vertex_local_pos(in: VsIn) -> vec3<f32> {
    let x = f32(in.packed0 & 0xFFu);
    let y = f32((in.packed0 >> 8u) & 0xFFu);
    let z = f32((in.packed0 >> 16u) & 0xFFu);
    return vec3<f32>(x, y, z);
}

// word 1: (the opaque mesh's tex_layer:12) face:3 (latent:1 ao:2, and the
// lamp's block:4 glow:1; nine bits nobody uses).
fn vertex_face(in: VsIn) -> u32 {
    return (in.packed1 >> 12u) & 0x7u;
}

// Which way a face's tile runs, by the packed `face`: the tile's two
// coordinates are the dot products of the position with these. A wall's row
// 0 is its top, so its second coordinate runs down (-y); its first runs to
// the right of someone who looks at the face from outside. Floors and
// ceilings take z, then x.
const TILE_U = array<vec3<f32>, 6>(
    vec3<f32>(0.0, 0.0, -1.0),
    vec3<f32>(0.0, 0.0, 1.0),
    vec3<f32>(0.0, 0.0, 1.0),
    vec3<f32>(0.0, 0.0, 1.0),
    vec3<f32>(1.0, 0.0, 0.0),
    vec3<f32>(-1.0, 0.0, 0.0),
);
const TILE_V = array<vec3<f32>, 6>(
    vec3<f32>(0.0, -1.0, 0.0),
    vec3<f32>(0.0, -1.0, 0.0),
    vec3<f32>(1.0, 0.0, 0.0),
    vec3<f32>(1.0, 0.0, 0.0),
    vec3<f32>(0.0, -1.0, 0.0),
    vec3<f32>(0.0, -1.0, 0.0),
);

// The tile coordinate of a corner that stands at `local_pos` (blocks, in its
// node, before anything moves it) on a face looking `face`: one tile is one
// block and the sampler repeats, so the tile is the position with a sign, up
// to a whole number of tiles nobody sees (`Vertex::tile`). No vertex stores
// one.
fn vertex_tile(local_pos: vec3<f32>, face: u32) -> vec2<f32> {
    return vec2<f32>(dot(local_pos, TILE_U[face]), dot(local_pos, TILE_V[face]));
}

// word 2: node_index:16 -- which entry of its arena's origins places it.
fn vertex_node_index(in: VsIn) -> u32 {
    return in.packed2 & 0xFFFFu;
}
