// Trees beyond the first ring (`docs/PROPOSAL_LOD_TRANSITIONS.md` §3 R2,
// issue #332): one instanced draw per model and trunk height (the real oak,
// levels 1-2; its silhouette in flat colours, level 3 -- decision 3, #433),
// from `cubara-render`'s own `trees.rs`.
//
// Lit and hazed exactly like `mesh.wgsl` -- same sun, ambient, AO and haze
// -- but from the plain `Frame` uniform `figure.wgsl` already reads, not
// `mesh.wgsl`'s pipeline `override` constants (decision 4, "from the same
// uniforms"). `mesh.wgsl` moved to overrides purely for the huge arena
// draw's per-fragment cost on tile-based GPUs (its own doc comment); a tree
// draw is a few hundred instances, so there is nothing to amortise an
// override rebuild against, and reading the uniform directly means a
// lighting change needs no second pipeline rebuild here.
//
// No discard, no alpha (decision 5): every fragment in each model is
// opaque, so hidden-surface removal stays on exactly as the voxels'.
//
// **Shaded as level 0 shades a tree** (#433 item 3): every model vertex
// carries the openness the voxel mesher baked for it, and is lit by
// `mix(ao_floor, 1, open)` as `mesh.wgsl` lights a block. **Moved with the
// ground under it** (#433): an instance's lift at full morph is the morph
// of the cell its trunk stands on, by the same factor (`morph.wgsl`).

struct Frame {
    view_proj: mat4x4<f32>,
    eye: vec4<f32>,
    sun_dir: vec4<f32>,
    // .w is diffuse_weight.
    sun_color: vec4<f32>,
    // .x ambient_low, .y ambient_high, .z ao_floor.
    ambient: vec4<f32>,
    fog_color: vec4<f32>,
    // .x fog_start, .y fog_end, .z time_of_day (unused here).
    fog: vec4<f32>,
    haze: vec4<f32>,
    // The render anchor (issue #379): every position in this shader, `eye`
    // included, is relative to it; only the height haze wants it back.
    anchor: vec4<f32>,
    // The distance morph's bands and eyes, as `mesh.wgsl` reads them
    // (`morph.wgsl`'s `morph_factor`).
    morph_band: array<vec4<f32>, 2>,
    morph_eye: array<vec4<f32>, 4>,
};

@group(0) @binding(0) var<uniform> frame: Frame;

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
    // Per-vertex, from the model (`trees.rs::TreeVertex`): local position
    // relative to the trunk's base block, a face normal, this corner's own
    // texel-tile coordinate, the texture layer (negative means "untextured,
    // use `color`"), a flat colour for the untextured case, and how open
    // the corner is (its baked AO, 0 to 1).
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) layer: f32,
    @location(4) color: vec3<f32>,
    @location(5) open: f32,
    // Per-instance (`trees.rs::TreeInstance`): where the model's local
    // origin stands relative to its node's origin, and one word laid out
    // as `mesh.wgsl`'s word 2 lays out the same things: the node's slot in
    // `node_origins` (bits 0-15), the morph's level (20-21) and the lift at
    // full morph, signed, in quarter blocks (22-31).
    @location(6) instance_pos: vec3<f32>,
    @location(7) packed: u32,
};

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) @interpolate(flat) normal: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) @interpolate(flat) layer: i32,
    @location(3) @interpolate(flat) color: vec3<f32>,
    @location(4) world_pos: vec3<f32>,
    // The corner's share of the light its AO leaves, interpolated over the
    // face as `mesh.wgsl`'s is.
    @location(5) shade: f32,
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

// The vertex at `world_pos`, lit as every tree vertex is.
fn placed(in: VsIn, world_pos: vec3<f32>) -> VsOut {
    var out: VsOut;
    out.clip_pos = frame.view_proj * vec4<f32>(world_pos, 1.0);
    out.normal = in.normal;
    out.uv = in.uv;
    out.layer = i32(in.layer);
    out.color = in.color;
    out.world_pos = world_pos;
    out.shade = mix(frame.ambient.z, 1.0, in.open);
    return out;
}

// **At rest**: every frame in which no node stands late.
@vertex
fn vs_main(in: VsIn) -> VsOut {
    let s = stands(in);
    return placed(in, s.foot + vec3<f32>(0.0, s.lift, 0.0) + in.position);
}

// **While some node stands late** (issue #423; `ChunkArena::any_late`): the
// same tree, and a late node's swept over every height it can stand at in
// what replaces the node -- up to its cell's envelope (`rise`) and down to
// its cell's lowest column (`drop`), by how late the node stands. The
// corners on each quad's upper edge, unless the face looks down, go up
// (`upper`, `trees.rs`'s `mark_upper`); every other corner goes down. So it
// never hides less than the finer node's tree, wherever that stands. Two
// attributes more than `vs_main` reads, and one read of `node_late`: a tree
// of a node at rest reads 0 there and is placed as `vs_main` places it.
@vertex
fn vs_late(
    in: VsIn,
    // `trees.rs::TreeInstance::sweep`: how far up, how far down, in blocks.
    @location(8) sweep: vec2<f32>,
    // `trees.rs::TreeVertex::upper`: 1 on a corner that goes up, else 0.
    @location(9) upper: f32,
) -> VsOut {
    let s = stands(in);
    let late = node_late[s.node_index] * (upper * sweep.x - (1.0 - upper) * sweep.y);
    return placed(in, s.foot + vec3<f32>(0.0, s.lift + late, 0.0) + in.position);
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let n = in.normal;
    let diffuse = max(dot(n, frame.sun_dir.xyz), 0.0) * frame.sun_color.w;
    let ambient = mix(frame.ambient.x, frame.ambient.y, n.y * 0.5 + 0.5);

    // Negative `layer` (the silhouette) reads `color`; a non-negative one
    // (the oak model) samples the block texture array. `select` evaluates
    // both arguments, so the layer is clamped to a valid index regardless of
    // which branch is actually used -- never an out-of-range read.
    let safe_layer = u32(max(in.layer, 0));
    let sampled = textureSample(tree_textures, tree_sampler, in.uv, safe_layer).rgb;
    let base = select(in.color, sampled, in.layer >= 0);

    let lit = base * frame.sun_color.rgb * (ambient + diffuse) * in.shade;

    // Same fog as the terrain and the figures: radial distance from the eye,
    // fading into `fog_color`, plus the height haze.
    let dist = distance(in.world_pos, frame.eye.xyz);
    let edge = select(0.0, smoothstep(frame.fog.x, frame.fog.y, dist), frame.fog.y > frame.fog.x);
    let fog_amount = max(edge, haze_amount(frame.eye.xyz, in.world_pos, frame.haze, frame.anchor.y));
    let color = mix(lit, frame.fog_color.rgb, fog_amount);
    return vec4<f32>(color, 1.0);
}
