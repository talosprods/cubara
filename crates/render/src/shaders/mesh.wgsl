// Packed node-local geometry, textured. Vertices carry a lattice position
// local to their node plus the light there, baked AO, a texture-array layer,
// a face direction, and the node index itself -- see
// docs/PHASE1_ARCHITECTURE.md §5.2 for the bit layout. A corner's tile
// coordinate is not carried: it follows from where the corner stands
// (`vertex_decode.wgsl`). World placement is a per-node origin add (scaled by
// the node's own lattice step) here, not a CPU-side translate.

// What moves with the hour -- the sun, the ambient and the haze's colour -- is
// read from the frame in the vertex stage and handed on in flat words
// (`light`, `haze_color`), so the fragment stage reads no uniform: one merely
// configured to be seen there cost Apple's tile-based GPU an occupancy cliff
// (BENCHMARKS.md's package-4 footnote), and a pipeline rebuilt for each hour
// would stutter. What stays a constant changes rarely, not every frame:
// `render.rs`'s `mesh_pipeline_constants` is the one place these are derived,
// and `SceneRenderer::set_lighting` rebuilds this pipeline in the background
// when the fog's range or the AO floor does change.
//
// The vertex stage also reads `eye`, `haze` (the height haze, `haze.wgsl`),
// `fog` (only while the edge fog moves, issue #491: see `moving_fog` below)
// and `anchor` (the render anchor, issue #379), per vertex; the haze's amount
// reaches the fragment stage packed with AO in `ao_haze`.
override ao_floor: f32 = 0.4;
// The haze of the eye in water per fragment (`haze.wgsl`): the density, or 0
// for the vertex stage's haze as it always was. A constant of a second
// pipeline, drawn only with the eye in water.
override uw_haze: f32 = 0.0;
// Real-distance units (blocks), same convention `Lighting` documents:
// fog_end <= fog_start means fog is off.
override fog_start: f32 = 0.0;
override fog_end: f32 = 0.0;
// (A, B) such that view_depth = A / (clip_pos.z + B) -- see the derivation
// on `render.rs`'s `reverse_z_depth_constants`, which this is fed from.
override depth_a: f32 = 0.1000050002500125;
override depth_b: f32 = 5.000250012500625e-05;
// The active render target's size, in pixels -- converts
// `@builtin(position).xy` (a framebuffer pixel) to NDC below, for radial
// fog's per-fragment ray direction. Rebuilt on resize
// (`SceneRenderer::resize`), same as the depth buffer.
override viewport_width: f32 = 1920.0;
override viewport_height: f32 = 1080.0;
override aspect: f32 = 1.7777777777777777;
// tan(30 deg): half of the fixed 60 deg vertical FOV `CameraUniform::look_view_proj`
// always builds. A `const`, not an `override` -- this engine has never
// varied FOV, so there is nothing to rebuild for.
const TAN_HALF_FOV: f32 = 0.5773502691896257;

// One origin per resident node, indexed by the node_index packed into word 2
// of each vertex (see crates/render/src/arena.rs). xyz is the node's min
// corner **relative to the render anchor** (issue #379: an exact integer
// subtraction on the CPU, so a node a million blocks out lands where a node
// at the origin does); w is its scale -- world units per lattice
// step (1.0 at level 0, 2^level above it, since a node's mesh is always a
// fixed 16^3 lattice regardless of how many chunks it spans, §6.2).
//
// Not @builtin(instance_index): block 1.4a tried that (first_instance set
// per indirect draw) and found it unreliable in both directions across real
// CI backends -- broken with multi_draw_indexed_indirect on one software
// DX12 adapter, broken in the plain draw_indexed fallback on a virtualized
// Metal adapter, no combination safe everywhere. §5.3 has the full story.
@group(1) @binding(0) var<storage, read> node_origins: array<vec4<f32>>;

@group(2) @binding(0) var block_textures: texture_2d_array<f32>;
@group(2) @binding(1) var block_sampler: sampler;

// `VsIn`, the packed vertex, and what every shader reads of it alike are
// `vertex_decode.wgsl`'s (prepended, `haze.rs`), with `FACE_NORMALS`.

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    // The face's light (`face.wgsl`'s `face_light`), three half floats,
    // resolved once per *vertex* rather than once per *fragment*:
    // greedy-meshed faces never bend across a triangle, so there is nothing
    // to interpolate, and the fragment stage reads no uniform for it.
    // `fs_main` unpacks it.
    @location(0) @interpolate(flat) light: vec2<u32>,
    // x: baked AO (0..1), y: height haze (0..1), z: how far the colour
    // has blended to the parent layer's (the colour morph, 0 where the two
    // layers are one), all per vertex.
    @location(1) ao_haze: vec3<f32>,
    @location(2) uv: vec2<f32>,
    // The texture layer (low 16 bits) and the parent level's layer here
    // (high 16; the colour morph, the layer itself where there is none),
    // in one flat varying: the fragment stage reads one input fewer.
    @location(3) @interpolate(flat) layers: u32,
    // The haze's colour here (`sky_colour.wgsl`): it differs with the
    // direction, so it is interpolated.
    @location(5) haze_color: vec3<f32>,
};

// `CRACK_SEAL`, how far a corner moves out of its quad, is `face.wgsl`'s:
// the far terrain's blocks seal their T-junctions with the same number.

@vertex
fn vs_main(in: VsIn) -> VsOut {
    // The position, the face, the tile that follows from them and the node
    // index are read by `vertex_decode.wgsl`, as `water.wgsl` reads them;
    // what follows is the opaque mesh's own.
    // word 1: tex_layer:12 face:3 latent:1 ao:2 block:4 glow:1
    let tex_layer = in.packed1 & 0xFFFu;
    let face = vertex_face(in);
    let latent = ((in.packed1 >> 15u) & 1u) == 1u;
    let ao_raw = (in.packed1 >> 16u) & 0x3u;

    // word 2: node_index:16 corner_u:1 corner_v:1 ao_width_log2:2
    //         morph_level:2 morph_delta:10 (read below)
    let node_index = vertex_node_index(in);
    let corner = (in.packed2 >> 16u) & 3u;
    let ao_width_log2 = (in.packed2 >> 18u) & 3u;

    let local_pos = vertex_local_pos(in);
    let node_origin = node_origins[node_index];
    let on_lattice = node_origin.xyz + local_pos * node_origin.w;

    // The distance morph (issue #380's study): word 2's bits 20-21 are the
    // level whose band moves this vertex, bits 22-31 how far up it moves at
    // full morph, signed, in quarter blocks (`Vertex::with_morph`) -- to its
    // parent cell's height. The factor is `cubara_world::morph::morph_factor`
    // of the selection's own distance (`morph_metric`; `morph.wgsl`), taken
    // where the vertex was meshed, so every vertex at one place moves alike
    // and no seam opens between the faces that share it; its vertical part
    // is that of the node's slab (its floor is a row of it), so no wall of
    // the node turns over. The floor, not the origin: a detail swap's slide
    // lowers the origin (`node_floor`, issue #380).
    let morph_level = (in.packed2 >> 20u) & 3u;
    let morph_delta = f32(bitcast<i32>(in.packed2) >> 22u) * 0.25;
    let metric = morph_metric(on_lattice, node_floor(node_origin.y), morph_level);
    let morph = morph_over(metric, morph_level);
    let on_grid = on_lattice + vec3<f32>(0.0, morph_delta * morph, 0.0);
    // Seal the cracks a greedy mesh's T-junctions leave: where a long quad's
    // edge passes a corner of the shorter quads beside it, the corner lands a
    // rounding error off the projected edge, and now and then a pixel centre
    // falls through to whatever is behind -- the sky, as single-pixel
    // sparkles (block 3.0a). Each corner moves out along its quad's two
    // in-plane axes (`Vertex::with_corner`) by CRACK_SEAL of its distance: a
    // twentieth of a pixel at 1080p wherever it is, far more than the
    // rounding and far less than anything that shows.
    // Written without indexing a vector by a computed axis: D3D's FXC refuses
    // that as an l-value ("not natively addressable"), found on Windows CI.
    let axis = face / 2u;
    let ua = (axis + 1u) % 3u;
    let va = (axis + 2u) % 3u;
    // In a node at rest -- every vertex of it at factor exactly 0
    // (`node_at_rest`), so every copy of a plane vertex is one position and
    // every face lies where the watertight pass judged it -- all the copies
    // of a point are sealed one way, the plane's (word 3's bits 30-31, XOR
    // the corner: `Vertex::with_rest_corner`, issue #469); in a node any part
    // of which the morph moves, each out of its own quad. Per node, not per
    // vertex: where the band starts inside a quad, a corner short of it
    // turned in toward its quad's middle while the quad's far corner had
    // already sunk, and the face beside it no longer covered the strip it
    // gave up -- a pixel of sky on the low flight, 232 blocks out. The
    // node's level is the vertex's morph level: the pass gives every copy it
    // turns its node's (a copy it does not turn is sealed alike either way).
    // A step, not a blend: half-way between the two a T-junction keeps only
    // part of its overlap, short of the snap in any view at small factors.
    let rest_corner = corner ^ ((in.packed3 >> 30u) & 3u);
    let sealed = select(corner, rest_corner, node_at_rest(node_origin.xyz, morph_level));
    let su = select(-1.0, 1.0, (sealed & 1u) != 0u);
    let sv = select(-1.0, 1.0, (sealed & 2u) != 0u);
    let outward = vec3<f32>(
        select(0.0, su, ua == 0u) + select(0.0, sv, va == 0u),
        select(0.0, su, ua == 1u) + select(0.0, sv, va == 1u),
        select(0.0, su, ua == 2u) + select(0.0, sv, va == 2u),
    );
    // A latent riser (`Vertex::with_latent`) has no height until the morph
    // opens it: its vertical seal grows with the morph, so unmorphed it
    // stays flat and morphed it overlaps the top face beside it like any
    // riser.
    let seal = outward * vec3<f32>(1.0, select(1.0, morph, latent), 1.0);
    let world_pos = on_grid + seal * (CRACK_SEAL * distance(on_grid, frame.eye.xyz));

    // AO (R1c, issue #327 decision 5): a coarse top face's corners carry
    // `ao_width_log2`, log2 of the cell's own width in blocks (`Vertex::
    // with_ao_width`; 0 -- one block -- for every level-0 vertex and every
    // wall). Scale the AO gradient's dark end toward 1.0 as the cell widens,
    // so a wide coarse cell's gradient still reads as about one block of
    // real darkening stretched over it, not the whole cell -- without this,
    // a riser's foot got an AO band `2^level` blocks wide and coarse rings
    // came out too dark. At width 1 this is exactly the old
    // `mix(ao_floor, 1.0, ao_frac)`, so level 0 is pixel-identical.
    let ao_frac = f32(ao_raw) / 3.0;
    let ao_width = f32(1u << ao_width_log2);
    let ao_floor_scaled = mix(ao_floor, 1.0, 1.0 - 1.0 / ao_width);
    // A vertex the watertight pass put on a quad's edge (issue #469,
    // `Vertex::with_own_openness`) carries the quad's shade there, in 255ths
    // (word 3, bits 21-28, with bit 29 set): a point of a shade ramp is not
    // a whole third. Every corner of a quad is lit by its AO bits as before.
    let own_open = (in.packed3 & (1u << 29u)) != 0u;
    let ao = select(
        mix(ao_floor_scaled, 1.0, ao_frac),
        mix(ao_floor, 1.0, f32((in.packed3 >> 21u) & 0xFFu) / 255.0),
        own_open,
    );

    // The colour morph (word 3, `Vertex::with_parent`): the texture layer
    // and the openness the parent level draws where this vertex goes at full
    // morph. Its light and its colour blend toward them by the same factor
    // that moves it, so at the end of its band a node shows its parent's
    // colours as well as its parent's shape, and the swap changes neither.
    // Bits as `Vertex::with_parent` packs them: layer 0-11, openness 12-19
    // (in 255ths), has-parent 20.
    let has_parent = (in.packed3 & (1u << 20u)) != 0u;
    let parent_layer = select(tex_layer, in.packed3 & 0xFFFu, has_parent);
    let parent_open = f32((in.packed3 >> 12u) & 0xFFu) / 255.0;
    let colour_morph = select(0.0, morph, has_parent);
    let lit_ao = mix(ao, mix(ao_floor, 1.0, parent_open), colour_morph);
    // The texture blends over the second half of the band only: its cost is
    // a second sample, and the first half is the near ground, most of the
    // frame's pixels (`docs/PHASE3_ARCHITECTURE.md` §9.6). The light needs
    // no sample and blends over the whole band.
    let blend = select(0.0, clamp(2.0 * colour_morph - 1.0, 0.0, 1.0), parent_layer != tex_layer);

    // The edge fog while it moves (issue #491, `render.rs`'s `FogReach`):
    // the fragment stage has its range as pipeline constants, which cannot
    // change every frame, so a frame whose fog is on its way from one range
    // to another flags the uniform's (`fog.w`) and it is carried here, per
    // vertex, with the haze -- the fragment stage takes the thicker of this
    // and its own. Unflagged, on every frame the fog is at rest, this adds
    // exactly 0.0 and the fragment stage's fog is all there is.
    let moving_fog = select(
        0.0,
        smoothstep(frame.fog.x, frame.fog.y, distance(world_pos, frame.eye.xyz)),
        frame.fog.w > 0.5 && frame.fog.y > frame.fog.x,
    );
    let haze = haze_amount(frame.eye.xyz, world_pos, frame.haze, frame.anchor.y);
    // Under water per fragment: the slot carries the eye's depth instead.

    var out: VsOut;
    // A node drawn below its place loses every depth tie (issue #380
    // amendment H). A detail swap's slide draws two nodes over one ground,
    // one of them lifted (`node_lifted`): the other stands at its place,
    // the cover (`crates/render/src/fade.rs`), and the two meshes' walls lie
    // in one plane with their textures a lift apart. Two meshes interpolate
    // one plane's depth only up to rounding, so which of them a pixel shows
    // would be arbitrary and change every frame as the lift does -- a
    // flicker the swap at once never shows. Moved back by
    // `LIFTED_DEPTH_SCALE` (`morph.wgsl`), the lifted node shows only where
    // it stands above the cover, which is what the slide is for. At rest no
    // node is lifted and `select` hands `clip.z` back untouched, bit for bit.
    let clip = frame.view_proj * vec4<f32>(world_pos, 1.0);
    out.clip_pos = vec4<f32>(
        clip.xy,
        select(clip.z, clip.z * LIFTED_DEPTH_SCALE, node_lifted(node_origin.y)),
        clip.w,
    );
    let light = face_light(FACE_NORMALS[face]);
    // Daylight (`light.wgsl`, `docs/LIGHT.md` §6.3): the level at this corner
    // (word 0, bits 24-27), turning into what the level above shows here
    // (bits 28-31) over the rings' band (`light_turned`), whether or not the
    // vertex moves over it, and whether or not its face has a parent's look.
    // It goes into the shade, so the pixel does nothing new.
    // The haze is light scattered on the way to the eye, and in a cave there
    // is none to scatter: without `* sky` a black wall glows blue.
    let own_sky = sky_curve(f32((in.packed0 >> 24u) & 0xFu));
    let parent_sky = sky_curve(f32(in.packed0 >> 28u));
    let sky = own_sky + (parent_sky - own_sky) * light_turned(metric);
    out.light = vec2<u32>(pack2x16float(light.rg), pack2x16float(vec2<f32>(light.b, 0.0)));
    out.haze_color = haze_colour(frame.eye.xyz, world_pos);
    out.ao_haze = vec3<f32>(lit_ao * seen_light(sky, light), max(haze * sky, moving_fog), blend);
    // The tile of where the corner was meshed, not of where the morph has
    // taken it -- but a latent riser was meshed with no rows at all, so its
    // tile counts the rows it has at full morph, one a block.
    out.uv = vertex_tile(
        local_pos + vec3<f32>(0.0, select(0.0, morph_delta, latent), 0.0),
        face,
    );
    out.layers = tex_layer | (parent_layer << 16u);
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    // The face's light, as `vs_main` packed it.
    let light = vec3<f32>(unpack2x16float(in.light.x), unpack2x16float(in.light.y).x);

    // Baked ambient occlusion darkens crevices; already resolved in vs_main
    // (R1c scales its floor by the corner's own cell width before this stage
    // ever sees it -- see vs_main's `ao_floor_scaled`).
    let ao = in.ao_haze.x;

    // The texture's screen-space gradients, taken here in uniform control
    // flow, so the parent layer can be sampled at the same mip under a
    // branch that most fragments skip (`textureSampleGrad`).
    let uv_dx = dpdx(in.uv);
    let uv_dy = dpdy(in.uv);
    let layer = in.layers & 0xFFFFu;
    var tex = textureSample(block_textures, block_sampler, in.uv, layer);
    if (in.ao_haze.z > 0.0) {
        let parent = textureSampleGrad(block_textures, block_sampler, in.uv, in.layers >> 16u, uv_dx, uv_dy);
        tex = mix(tex, parent, in.ao_haze.z);
    }
    let lit = tex.rgb * light * ao;

    // Radial distance fog, fading toward the frame's haze colour (the sky's,
    // and the water's under water) rather than a hard render-radius edge.
    // Radial (true distance from the eye), not planar (view-axis depth) --
    // planar fog shipped first because it was reachable with zero varyings,
    // but it has a real, player-visible artifact: the same mountain reads
    // foggier dead ahead than at the screen edge, since off-axis geometry at
    // equal depth is actually farther away. Radial fixes that, and turned
    // out to cost nothing extra once fog was already override-based rather
    // than a uniform read (measured -- see BENCHMARKS.md's package-4
    // footnote, variant I).
    //
    // view_depth recovers from `@builtin(position).z` exactly as before:
    // `reverse_z` only flips the z output row of an otherwise-standard
    // perspective projection, so `view_depth = depth_a / (clip_pos.z +
    // depth_b)` (`render.rs`'s `reverse_z_depth_constants`, pinned against
    // the real projection matrix by a unit test there).
    //
    // Radial distance from view_depth needs the ray direction too, which
    // comes from `@builtin(position).xy` -- the framebuffer pixel, converted
    // to NDC with the viewport size -- rather than `@builtin(position).w`:
    // wgpu 24's DX12 backend has a real naga/HLSL bug reading `.w` in the
    // fragment stage (see mesh_fog_from_clip_pos_z's own history), so this
    // shader stays clear of that builtin's `.w`/`.z` components beyond the
    // `.z` already established safe, and never touches `.w` at all. For a
    // symmetric perspective frustum, radial = view_depth * sqrt(1 +
    // (ndc_x*TAN_HALF_FOV*aspect)^2 + (ndc_y*TAN_HALF_FOV)^2) -- the same
    // relationship the projection matrix itself encodes, evaluated per
    // fragment instead of carried across as a varying.
    //
    // `fog_end <= fog_start` is "fog off" ([`Lighting`]'s documented
    // convention), checked explicitly rather than relied on via a huge
    // sentinel distance: `select` here means a disabled fog never evaluates
    // `smoothstep` on an equal-edges range, whose result WGSL leaves
    // unspecified.
    let view_depth = depth_a / (in.clip_pos.z + depth_b);
    let ndc_x = (in.clip_pos.x / viewport_width) * 2.0 - 1.0;
    let ndc_y = 1.0 - (in.clip_pos.y / viewport_height) * 2.0;
    let off_axis_x = ndc_x * TAN_HALF_FOV * aspect;
    let off_axis_y = ndc_y * TAN_HALF_FOV;
    let radial = view_depth * sqrt(1.0 + off_axis_x * off_axis_x + off_axis_y * off_axis_y);
    let edge = select(0.0, smoothstep(fog_start, fog_end, radial), fog_end > fog_start);
    let uw = 1.0 - exp(-uw_haze * radial);
    let fog_amount = select(max(edge, in.ao_haze.y), max(edge, uw), uw_haze > 0.0);
    let color = mix(lit, in.haze_color, fog_amount);
    return vec4<f32>(color, 1.0);
}
