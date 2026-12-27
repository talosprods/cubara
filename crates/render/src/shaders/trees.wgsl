// Trees beyond the first ring (`docs/PROPOSAL_LOD_TRANSITIONS.md` §3 R2,
// issue #332): one instanced draw per model and trunk height (the real oak,
// levels 1-2; its silhouette in flat colours, level 3 -- decision 3, #433),
// from `cubara-render`'s own `trees.rs`.
//
// Lit and hazed like `mesh.wgsl` -- same sun, shade, AO and haze, its light by
// `face.wgsl`'s `face_light` -- and like it at each corner, so that the
// fragment stage reads no uniform: a wood covers much of the screen, and on
// Apple's tile-based GPU a fragment stage that works its haze out of the
// frame costs in one step what nothing else in it does (`BENCHMARKS.md` ⁶⁰).
//
// **Of a model only the faces toward the eye are drawn** (#365): it lies in the
// buffers as slots of two faces that the eye never sees both
// (`trees.rs`'s `face_slots`), and the vertex stage takes the one on the eye's
// side. The other half looks away and is not handed over at all.
//
// No discard, no alpha (decision 5): every fragment in each model is
// opaque, so hidden-surface removal stays on exactly as the voxels'.
//
// **Shaded as level 0 shades a tree** (#433 item 3): every model vertex
// carries the openness the voxel mesher baked for it, and is lit by
// `mix(ao_floor, 1, open)` as `mesh.wgsl` lights a block. **Moved with the
// ground under it** (#433): an instance's lift at full morph is the morph
// of the cell its trunk stands on, by the same factor (`morph.wgsl`).

// The same per-node origins `mesh.wgsl` reads (`crates/render/src/arena.rs`):
// an instance stands relative to its node (issue #379 decision 2, so a
// render-anchor rebase rewrites one vec4 per node and no instance), and this
// is where the node stands. Only xyz: a tree position is in blocks already,
// not in the node's lattice units, so `.w` (the lattice scale) is not applied.
@group(1) @binding(0) var<storage, read> node_origins: array<vec4<f32>>;
// How late each node stands, by slot (issue #423, `crates/render/src/late.rs`):
// 0 at rest. A late node's tree is drawn swept up by its rise times this.
// **Read by `vs_late` alone**: the pipeline the trees are drawn with while
// some node stands late. At rest they are drawn by `vs_main`, which reads
// neither this nor the two attributes the sweep needs -- what a tree vertex
// cost before the cover pass existed, and not an instruction more.
@group(1) @binding(1) var<storage, read> node_late: array<f32>;

@group(2) @binding(0) var tree_textures: texture_2d_array<f32>;
@group(2) @binding(1) var tree_sampler: sampler;

struct VsIn {
    // Per corner of a slot (`trees.rs::TreeCorner`), of its face that looks
    // along its axis' positive way and then of the one that looks the other:
    // where it stands relative to the trunk's base block; this corner's own
    // texel-tile coordinate, the texture layer (negative means "untextured,
    // use the colour") and how open the corner is (its baked AO, 0 to 1); and
    // the flat colour for the untextured case.
    @location(0) plus_at: vec3<f32>,
    @location(1) plus_look: vec4<f32>,
    @location(2) plus_color: vec3<f32>,
    @location(3) minus_at: vec3<f32>,
    @location(4) minus_look: vec4<f32>,
    @location(5) minus_color: vec3<f32>,
    // The axis the slot's faces lie across (0, 1 or 2), and where along it the
    // eye goes over from the one to the other.
    @location(10) slot: vec2<f32>,
    // Per-instance (`trees.rs::TreeInstance`): where the model's local
    // origin stands relative to its node's origin, and one word laid out
    // as `mesh.wgsl`'s word 2 lays out the same things: the node's slot in
    // `node_origins` (bits 0-15), the morph's level (20-21) and the lift at
    // full morph, signed, in quarter blocks (22-31). And between them how a tree
    // of a wood looks: its quarter turns (16-17) and its leaves' shade (18-19),
    // both zero for the lone oak.
    @location(6) instance_pos: vec3<f32>,
    @location(7) packed: u32,
};

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    // What is left here of the texture's colour: the light on the face, the
    // share of it the corner's AO leaves, and what the haze lets through.
    @location(0) light: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) @interpolate(flat) layer: i32,
    // The haze between here and the eye, by its own light.
    @location(3) haze: vec3<f32>,
};

// A corner of the face its slot shows, as its tree stands.
struct Corner {
    position: vec3<f32>,
    normal: vec3<f32>,
    uv: vec2<f32>,
    layer: f32,
    color: vec3<f32>,
    open: f32,
    // Whether that is the slot's first face, which looks the positive way.
    plus: bool,
};

// Where the tree's node stands it: the trunk's foot, and how far the
// distance morph lifts the whole tree with the ground under it.
struct Stands {
    foot: vec3<f32>,
    lift: f32,
    node_index: u32,
};

fn stands(in: VsIn) -> Stands {
    let node_index = in.packed & 0xFFFFu;
    let morph_level = (in.packed >> 20u) & 3u;
    let morph_delta = f32(bitcast<i32>(in.packed) >> 22u) * 0.25;
    let origin = node_origins[node_index];
    let foot = origin.xyz + in.instance_pos;
    // The factor where the ground under the trunk was meshed: the middle of
    // its base block's floor, in the slab of the block under it -- a row of
    // the node that draws that ground's top, whichever node draws the tree.
    // Counted from the node's floor, not its origin, which a detail swap's
    // slide lowers (`node_floor`, issue #380).
    let under = node_floor(origin.y) + in.instance_pos.y - 1.0;
    let lift = morph_delta
        * morph_factor(foot + vec3<f32>(0.5, 0.0, 0.5), under, morph_level);
    return Stands(foot, lift, node_index);
}

// **The face of the slot on the eye's side, as its tree looks**
// (`docs/BIOMES.md` §7.5): turned about the middle of its trunk, a leaf
// (`color.x` 1) in the texture of the tree's shade of green, which lie one after
// the other. When the eye is between the slot's two faces neither looks at it,
// and whichever is taken winds away and is culled.
fn facing(in: VsIn, s: Stands) -> Corner {
    let turn = (in.packed >> 16u) & 3u;
    let shade = f32((in.packed >> 18u) & 3u);
    let way = 1.0 - f32(turn & 2u);
    let along = way * f32(1u - (turn & 1u));
    let across = way * f32(turn & 1u);
    // The eye as the model has it: from the middle of the trunk's foot, the
    // tree's turn taken back.
    let e = frame.eye.xyz - (s.foot + vec3<f32>(0.5, s.lift, 0.5));
    let eye = vec3<f32>(e.x * along + e.z * across, e.y, e.z * along - e.x * across)
        + vec3<f32>(0.5, 0.0, 0.5);
    let axis = select(vec3<f32>(0.0), vec3<f32>(1.0), vec3<f32>(in.slot.x) == vec3<f32>(0.0, 1.0, 2.0));
    let plus = dot(eye, axis) > in.slot.y;
    let at = select(in.minus_at, in.plus_at, plus);
    let look = select(in.minus_look, in.plus_look, plus);
    let n = select(-axis, axis, plus);
    let p = at.xz - 0.5;
    var out: Corner;
    out.position = vec3<f32>(p.x * along - p.y * across, at.y, p.x * across + p.y * along)
        + vec3<f32>(0.5, 0.0, 0.5);
    out.normal = vec3<f32>(n.x * along - n.z * across, n.y, n.x * across + n.z * along);
    out.uv = look.xy;
    out.color = select(in.minus_color, in.plus_color, plus);
    out.layer = look.z + trunc(out.color.x * shade);
    out.open = look.w;
    out.plus = plus;
    return out;
}

// How much of what stands at `world_pos` the haze hides: the terrain's and the
// figures' fog, by the radial distance from the eye, and the height haze.
fn hidden_at(world_pos: vec3<f32>) -> f32 {
    let dist = distance(world_pos, frame.eye.xyz);
    let edge = select(0.0, smoothstep(frame.fog.x, frame.fog.y, dist), frame.fog.y > frame.fog.x);
    return max(edge, haze_amount(frame.eye.xyz, world_pos, frame.haze, frame.anchor.y));
}

// The corner `c` at `world_pos`, lit and hazed as every tree's is.
fn placed(c: Corner, world_pos: vec3<f32>) -> VsOut {
    var out: VsOut;
    out.clip_pos = frame.view_proj * vec4<f32>(world_pos, 1.0);
    out.uv = c.uv;
    out.layer = i32(c.layer);
    // (Of a texture `color.y` is the share of the daylight it stands in: 1, but in the
    // shade of a wood's crowns.)
    let own = select(c.color, vec3<f32>(c.color.y), c.layer >= 0.0);
    let hidden = hidden_at(world_pos);
    out.light = own * face_light(c.normal) * (mix(frame.ambient.z, 1.0, c.open) * (1.0 - hidden));
    out.haze = haze_colour(frame.eye.xyz, world_pos) * hidden;
    return out;
}

// **At rest**: every frame in which no node stands late.
@vertex
fn vs_main(in: VsIn) -> VsOut {
    let s = stands(in);
    let c = facing(in, s);
    return placed(c, s.foot + vec3<f32>(0.0, s.lift, 0.0) + c.position);
}

// **While some node stands late** (issue #423; `ChunkArena::any_late`): the
// same tree, and a late node's swept over every height it can stand at in
// what replaces the node -- up to its cell's envelope (`rise`) and down to
// its cell's lowest column (`drop`), by how late the node stands. The
// corners on each quad's upper edge, unless the face looks down, go up
// (`upper`, `trees.rs`'s `mark_upper`); every other corner goes down. So it
// never hides less than the finer node's tree, wherever that stands. (A top
// goes up and an underside down, away from each other, so the eye still sees
// no more than one of a slot's faces.) Two attributes more than `vs_main`
// reads, and one read of `node_late`: a tree of a node at rest reads 0 there
// and is placed as `vs_main` places it.
@vertex
fn vs_late(
    in: VsIn,
    // `trees.rs::TreeInstance::sweep`: how far up, how far down, in blocks.
    @location(8) sweep: vec2<f32>,
    // `trees.rs::TreeCorner::upper`: 1 on a corner that goes up, else 0, of
    // the slot's first face and of its second.
    @location(9) upper: vec2<f32>,
) -> VsOut {
    let s = stands(in);
    let c = facing(in, s);
    let up = select(upper.y, upper.x, c.plus);
    let late = node_late[s.node_index] * (up * sweep.x - (1.0 - up) * sweep.y);
    return placed(c, s.foot + vec3<f32>(0.0, s.lift + late, 0.0) + c.position);
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    return tree_colour(in);
}

fn tree_colour(in: VsOut) -> vec4<f32> {
    // Negative `layer` (the silhouette) has its colour in `light`; a
    // non-negative one (the oak model) samples the block texture array.
    // `select` evaluates both arguments, so the layer is clamped to a valid
    // index regardless of which branch is actually used -- never an
    // out-of-range read.
    let safe_layer = u32(max(in.layer, 0));
    let sampled = textureSample(tree_textures, tree_sampler, in.uv, safe_layer).rgb;
    return vec4<f32>(select(vec3<f32>(1.0), sampled, in.layer >= 0) * in.light + in.haze, 1.0);
}
