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
    let band_pair = frame.morph_band[level >> 1u];
    let band = select(band_pair.xy, band_pair.zw, (level & 1u) == 1u);
    let eye = frame.morph_eye[level].xyz;
    let slab = f32(32u << level);
    let slab_floor = floor(row / slab) * slab;
    let v = max(max(slab_floor - eye.y, eye.y - (slab_floor + slab)), 0.0);
    let vertical = max(v, frame.morph_eye[0].w * (v - frame.morph_eye[1].w));
    let metric = max(length(at.xz - eye.xz), vertical);
    return clamp((metric - band.x) / max(band.y - band.x, 1e-6), 0.0, 1.0);
}
