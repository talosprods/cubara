// The distance morph's factor (issue #380's study; CDLOD geomorphing):
// how far, 0 to 1, a vertex of a node at `level` has moved toward its
// parent's height, measured where it was meshed (`at`, relative to the
// render anchor). `cubara_world::morph::morph_factor` over `morph_metric`
// is its CPU twin.
//
// One function for every shader a thing moves with the ground in: the
// terrain (`mesh.wgsl`) and the trees standing on it (`trees.wgsl`, issue
// #433), so a tree and the ground under its trunk move by one factor. Both
// declare `frame` with the morph's `morph_band` and `morph_eye` after
// `anchor` (`render.rs`'s `FrameUniform`); WGSL resolves a module-scope name
// wherever it is declared.
//
// The metric's vertical part is measured to the vertex's **slab**: the rows
// of the parent-level node holding block row `row` (relative to the anchor,
// which is a multiple of every slab's height, so the slab is found here
// exactly) -- `cubara_world::morph::slab_gap`. So every vertex of a vertical
// line inside a slab has one factor and no wall turns over (issue #460: at
// the down flight's eye, a riser's foot taken at its own height ran ahead of
// its top, passed it, and faced the eye from the side the arena drops). It
// counts height once near the eye and `squash` times as fast beyond
// (`cubara_world::morph::squashed_height`): `max(v, squash * (v - shift))`,
// the squash in `morph_eye[0].w` and the shift, in blocks, in
// `morph_eye[1].w` -- so a vertex fewer than `NEAR_EXACT` blocks away in a
// straight line is never in level 0's band.
fn morph_factor(at: vec3<f32>, row: f32, level: u32) -> f32 {
    return morph_over(morph_metric(at, row, level), level);
}

// The metric itself: `cubara_world::morph::morph_metric`.
fn morph_metric(at: vec3<f32>, row: f32, level: u32) -> f32 {
    let eye = frame.morph_eye[level].xyz;
    let slab = f32(32u << level);
    let slab_floor = floor(row / slab) * slab;
    let v = max(max(slab_floor - eye.y, eye.y - (slab_floor + slab)), 0.0);
    let vertical = max(v, frame.morph_eye[0].w * (v - frame.morph_eye[1].w));
    return max(length(at.xz - eye.xz), vertical);
}

// How far through `level`'s band `metric` is.
fn morph_over(metric: f32, level: u32) -> f32 {
    let band_pair = frame.morph_band[level >> 1u];
    return through(metric, select(band_pair.xy, band_pair.zw, (level & 1u) == 1u));
}

fn through(metric: f32, band: vec2<f32>) -> f32 {
    return clamp((metric - band.x) / max(band.y - band.x, 1e-6), 0.0, 1.0);
}

// How far, 0 to 1, the daylight of a vertex at `metric` has turned into what
// the level above shows there (`docs/LIGHT.md` §6.2): over level 0's band of
// the ring schedule, from `morph_eye[2].w` to `morph_eye[3].w` -- **also
// where no height moves over it**. Where a swap dissolves (issue #492) every
// level stands at its own heights and its band above is never reached, but
// the shade under a wood is still the finest level's alone: whole at the
// ring's edge, it would dissolve into the daylight of the level above. Only
// level 0's vertices hold two different lights, so one band is enough, and
// the metric may be that of the vertex's own level.
fn light_turned(metric: f32) -> f32 {
    return through(metric, vec2<f32>(frame.morph_eye[2].w, frame.morph_eye[3].w));
}

// The floor of the node whose origin, relative to the anchor, is `y` --
// **what a node's origin says of its slab while a detail swap slides it**
// (issue #380, R6): a sliding node is drawn below its place, its origin
// lowered by the lift (`crates/render/src/arena.rs`'s `set_lift`), and
// read as the floor that origin would put half the sliding nodes -- every
// node whose floor is a slab's -- in the slab below. A node's floor is a
// multiple of 16 blocks from the anchor and a lift is under 8
// (`cubara_render::MAX_LIFT`), so the nearest multiple of 16 is the floor, exactly.
// `cubara_render::node_floor` is its CPU twin.
fn node_floor(y: f32) -> f32 {
    return round(y / 16.0) * 16.0;
}

// Whether the node whose origin, relative to the anchor, is `y` is drawn
// below its place -- sliding in a detail swap (issue #380 amendment H): its
// origin is its floor exactly when it is not (`node_floor`; a node at rest
// stands on a multiple of 16 blocks, an exact `f32`). A lift too small to
// move the origin's `f32` at all reads as none, and draws nothing other
// than the node at its place. `cubara_render::node_lifted` is its CPU twin.
fn node_lifted(y: f32) -> bool {
    return y != node_floor(y);
}

// How far back a lifted node's depth is drawn (issue #380 amendment H):
// `mesh.wgsl` multiplies its clip `z` by this, so under reverse-z it moves
// 2^-18 of its depth farther -- 32 to 64 ulps of a depth value, against the
// few by which two meshes' interpolations of one plane differ; 0.0008
// blocks at 200, 0.004 at 1,000 -- and loses every depth tie with a node at
// its place. 1 - 2^-18 is an exact `f32`. **Chosen, not derived.** `x`, `y`
// and `w` are untouched, so what a node covers is too.
const LIFTED_DEPTH_SCALE: f32 = 1.0 - 1.0 / 262144.0;

// Whether every vertex of the level-`level` node whose min corner, relative
// to the anchor, is `origin` is at factor 0: the node's farthest corner from
// its level's eye, horizontally, short of that level's band. The metric's
// vertical part is the node's slab's, one for the whole node, so that corner
// has the node's largest metric. The level is the caller's: `node_origins.w`
// is 1 at every level (`cubara_world::mesh::mesh_node`'s baked scale).
// `mesh.wgsl` seals toward the rest corner only in such a node (issue #469):
// there every copy of a plane vertex is one position and every face lies
// where the watertight pass judged it at rest. A level whose band no metric
// reaches is always at rest. `cubara_world::morph::node_at_rest` is its CPU
// twin.
fn node_at_rest(origin: vec3<f32>, level: u32) -> bool {
    let eye = frame.morph_eye[level].xyz;
    let lo = origin.xz;
    let hi = lo + vec2<f32>(f32(16u << level));
    let far = select(lo, hi, abs(hi - eye.xz) > abs(lo - eye.xz));
    return morph_factor(vec3<f32>(far.x, origin.y, far.y), node_floor(origin.y), level) == 0.0;
}
