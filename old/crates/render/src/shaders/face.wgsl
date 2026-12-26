// What a face is, whichever pipeline draws it: how it is lit, and how far a
// block's corners are pushed out to seal a greedy mesh's T-junctions.
// Prepended to every scene shader after `frame.wgsl` (`haze.rs` builds the
// sources), so a far wall, a near wall, a tree and a player under one sky are
// lit alike because they run the same lines, not copies of them.

// The light on a face of unit normal `n`, before its colour and any ambient
// occlusion: the shade, which is the light of that part of the sky the face
// looks at (`render.rs`'s `Shade`: up, down, a wall on the sun's side of the
// sky, a wall on the other), plus the sun's (or the moon's) diffuse term.
// `sun_dir` is normalized on the CPU (`Lighting`'s doc comment); not
// renormalized here. The CPU's form is `aggregate::face_light`. This is for
// what turns, as a body does; a block asks `block_light`.
fn face_light(n: vec3<f32>) -> vec3<f32> {
    let to_the_sun = 0.5 + 0.5 * dot(n.xz, frame.ambient.xy);
    let wall = mix(frame.shade[3].rgb, frame.shade[2].rgb, to_the_sun);
    let level = select(frame.shade[1].rgb, frame.shade[0].rgb, n.y > 0.0);
    return mix(wall, level, abs(n.y))
        + frame.sun_color.rgb * (max(dot(n, frame.sun_dir.xyz), 0.0) * frame.sun_color.w);
}

// The same on one of a block's six faces, in the order of `vertex_decode.wgsl`'s
// `FACE_NORMALS`. The CPU works the six out once a frame: a wide view has close
// to a million corners, and they all ask.
fn block_light(face: u32) -> vec3<f32> {
    return frame.faces[face].rgb;
}

// On such a face of water: a smooth surface, that a low sun does not gild as it
// does the top of the land (`Shade::on_water`), and that keeps less of its light
// in the dark, for no lake outshines the sky over it (`sky.rs`'s `water_share`).
fn water_light(face: u32) -> vec3<f32> {
    return frame.faces[face + 6u].rgb;
}

// How far a corner moves out of its quad, per block of distance from the eye:
// 0.06 of a pixel at 1080p with a 60-degree field of view (a pixel is about
// 0.97 milliradians there). See `mesh.wgsl`'s `vs_main`, and `far.wgsl`'s.
//
// Issue #397: the down flight (`--bench flight --eye 8,450,8 --look
// 0.4,-0.8,0.2`) still confirmed a one-frame, single-pixel hole at 0.05 px
// (the value #321/BENCHMARKS.md footnote 81 picked), in 5 of 7 runs on a
// quiet machine, clustered at one spot (t ~ 11.6-11.9 s, screen x 813-817,
// y 688-706). Traced (`cubara_world::raycast` + `cubara_world::mesh::
// mesh_node`, same seed/registry, no GPU) to a real greedy-mesh T-junction:
// node (level 0, [12, 1, 4])'s top face has a 14-cell-long quad (z 7..8,
// x 2..16) beside a fragmented row (z 8..9, several shorter quads); the
// ray's continuous plane intersection lands within 0.03-0.05 blocks of
// their shared edge -- under a third of a pixel at this ~193-block range,
// i.e. already inside 0.05 px's own margin. 0.06 px (this value) closed it
// in 11 of 11 `--bench flight` runs afterward (6 at this exact value, 5
// more at 0.07 px) with the goldens still well inside tolerance (`terrain`
// 0.31%, `lod_boundary` 0.09%, against 0.5%) -- see the PR for the full
// before/after. A *static* single-frame re-render of the same node from
// the same eye (headless, and the bench's own "finished" pass) never shows
// the gap; only the continuously-streamed live pass does, intermittently --
// consistent with a borderline case landing right at the shader's own
// floating-point margin, not a stable geometric one a CPU test can pin.
// That is also why this fix is a measured margin increase on the existing
// mechanism, not a redesign: nothing here found a different class (a
// same-level node seam, a voxel/far-terrain seam, or a depth-precision
// bug) to fix instead.
//
// Issue #422 (decision 4, "re-evaluated, not carried over blindly"): the far
// terrain's blocks are a greedy mesh too -- merged tops beside unmerged ones,
// walls merged along a row, a fine patch's faces against a coarser
// neighbour's -- so they have the same T-junctions, of the same size in
// pixels: the rounding is in the projection, which does not know which
// pipeline a corner came from. The seal is an angle, so it is the same 0.06 px
// at any distance, and the far terrain takes the same one rather than a
// second number with nothing measured behind it.
const CRACK_SEAL: f32 = 0.00006;
