// The cover pass (issue #423; `docs/PHASE3_ARCHITECTURE.md` §9.25). A coarse
// node drawn **late** -- nearer the camera than the distance at which it
// should already have been replaced by finer nodes, whose meshes have not
// landed -- draws each of its top faces that rise a second time, raised by
// how late it is times the face's rise (`cubara_voxel::CoverVertex`: up to
// the highest column under the face, which no finer level draws ground
// above), and closed by walls down to where the face stands. So a late node
// is never lower than what replaces it, however slow the machine: a late
// split shows land where the finished frame has sky, never sky where it has
// land. Nothing here is drawn at rest: no node is drawn that near
// (`crates/render/src/late.rs`, which picks the nodes and their rise).
//
// **The vertices are the cover's own** (`cubara_voxel::LateCover`), a copy
// of each rising top's four corners that the arena keeps behind the node's
// own vertices (`ChunkArena::insert_covered`), not the vertices `mesh.wgsl`
// draws: 16 bytes each, laid out as a `Vertex` in words 0 to 2 -- but the
// tile fields carry the face's extent at every corner, and the corner bits
// say which side of **the face** the corner is on (read off where it stands
// in the mesher's quad, so the watertight pass's seal directions and splits
// of issue #469 never reach here) -- and word 3 is the rise in whole blocks
// and, in its upper half, the texture layer the walls wear: the side of the
// block whose top it is, as the risers of what replaces the node
// (`cubara_voxel::WallLayers`). Only tops that rise have a copy; a face that does not, and a
// face that is not a top, is drawn nowhere.
//
// Each top that rises is drawn three times, **once by each of three
// pipelines** that differ only in their vertex entry point: the raised face
// (`vs_cover_top`), the wall across x on the eye's side (`vs_cover_wall_x`)
// and the wall across z on the eye's side (`vs_cover_wall_z`) -- the faces
// of its box that can face the eye, each drawn only when it does. The two
// walls behind are never seen past the box's own faces, and from inside the
// box none is needed: a ray from there meets the face the box stands on,
// which the main pass draws, or leaves the box where no finer ground stands
// over it. How late its node stands, 0 to 1 (`late_rise`), is `node_late` at
// the node's slot. Each box is closed on its own -- its foot stands on the
// face it rises from -- so it needs nothing of the nodes around it. A wall's
// corners come from the face's own, by the extent and the side each carries.
//
// **No `instance_index`, no `vertex_index`.** Which of the three faces a
// vertex belongs to is the pipeline's entry point, not an instance: the
// first version drew three instances and read `@builtin(instance_index)`,
// and on macOS CI's virtualized Metal adapter one whole node's instanced
// draw came out as nothing (§9.25; the same adapter that failed #43's
// instanced fallback, `docs/PHASE1_ARCHITECTURE.md` §5.3). So the cover is
// drawn as the terrain is -- the arena's indirect draws, one instance each
// (`ChunkArena::encode_late_covers`) -- and, drawn indirectly, must read
// neither builtin (`scripts/check-architecture.sh`, Rule 5).
//
// Lit as the trees are (`trees.wgsl`): from the frame uniform -- the sun, the
// hemisphere ambient (`face.wgsl`'s `face_brightness`), fog and haze as
// `mesh.wgsl` -- the raised face with its own baked shade, the walls open.

struct Frame {
    view_proj: mat4x4<f32>,
    eye: vec4<f32>,
    sun_dir: vec4<f32>,
    // .w is diffuse_weight.
    sun_color: vec4<f32>,
    // .x ambient_low, .y ambient_high, .z ao_floor.
    ambient: vec4<f32>,
    fog_color: vec4<f32>,
    // .x fog_start, .y fog_end.
    fog: vec4<f32>,
    haze: vec4<f32>,
    anchor: vec4<f32>,
    // The distance morph's bands and eyes (`morph.wgsl`), so the face's foot
    // is where `mesh.wgsl` draws the face.
    morph_band: array<vec4<f32>, 2>,
    morph_eye: array<vec4<f32>, 4>,
};

@group(0) @binding(0) var<uniform> frame: Frame;
@group(1) @binding(0) var<storage, read> node_origins: array<vec4<f32>>;
// How late each node stands, by slot (`ChunkArena`'s `late`): 0 at rest.
@group(1) @binding(1) var<storage, read> node_late: array<f32>;
@group(2) @binding(0) var block_textures: texture_2d_array<f32>;
@group(2) @binding(1) var block_sampler: sampler;

struct VsIn {
    @location(0) packed0: u32,
    @location(1) packed1: u32,
    @location(2) packed2: u32,
    @location(3) packed3: u32,
};

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) @interpolate(flat) normal: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) @interpolate(flat) layer: u32,
    @location(3) world_pos: vec3<f32>,
    @location(4) shade: f32,
};

// The raised face.
@vertex
fn vs_cover_top(in: VsIn) -> VsOut {
    return cover_vertex(in, 0u);
}

// The wall across x on the eye's side.
@vertex
fn vs_cover_wall_x(in: VsIn) -> VsOut {
    return cover_vertex(in, 1u);
}

// The wall across z on the eye's side.
@vertex
fn vs_cover_wall_z(in: VsIn) -> VsOut {
    return cover_vertex(in, 2u);
}

// One corner of the box's face `part` (0: the raised face, 1: the wall
// across x, 2: the wall across z) over the top face this vertex is a corner
// of.
fn cover_vertex(in: VsIn, part: u32) -> VsOut {
    var out: VsOut;
    // Nowhere: past the far end of a reverse-z depth range, so clipped.
    out.clip_pos = vec4<f32>(0.0, 0.0, -1.0, 1.0);
    out.normal = vec3<f32>(0.0, 1.0, 0.0);
    out.uv = vec2<f32>(0.0, 0.0);
    out.layer = 0u;
    out.world_pos = vec3<f32>(0.0, 0.0, 0.0);
    out.shade = 1.0;

    let node_index = in.packed2 & 0xFFFFu;
    // Word 3 of a cover vertex: its face's rise, in whole blocks, and the
    // layer of its walls.
    let lift = f32(in.packed3 & 0xFFFFu) * node_late[node_index];
    let wall_layer = in.packed3 >> 16u;
    if (lift <= 0.0) {
        return out;
    }

    // The corner as `mesh.wgsl` places the quad's, its morph included.
    let local = vec3<f32>(
        f32(in.packed0 & 0x3FFu),
        f32((in.packed0 >> 10u) & 0x3FFu),
        f32((in.packed0 >> 20u) & 0x3FFu),
    );
    let ao_raw = (in.packed0 >> 30u) & 0x3u;
    let tex_layer = in.packed1 & 0xFFFu;
    // The face's extent in blocks: along z (the u tile field) and x (v).
    let extent_z = f32((in.packed1 >> 15u) & 0xFFu);
    let extent_x = f32((in.packed1 >> 23u) & 0xFFu);
    let corner = (in.packed2 >> 16u) & 3u;
    let ao_width_log2 = (in.packed2 >> 18u) & 3u;
    let morph_level = (in.packed2 >> 20u) & 3u;
    let morph_delta = f32(bitcast<i32>(in.packed2) >> 22u) * 0.25;
    let origin = node_origins[node_index];
    let on_lattice = origin.xyz + local * origin.w;
    let foot = on_lattice.y
        + morph_delta * morph_factor(on_lattice, node_floor(origin.y), morph_level);

    // Which side of the face this corner is on: along z (`a`) and x (`b`).
    let a = select(0.0, 1.0, (corner & 1u) != 0u);
    let b = select(0.0, 1.0, (corner & 2u) != 0u);
    let x0 = on_lattice.x - b * extent_x;
    let z0 = on_lattice.z - a * extent_z;
    let x = x0 + b * extent_x;
    let z = z0 + a * extent_z;

    // Which of the box's faces this instance is, and whether it faces the
    // eye -- decided per face, from what all four corners share (the face's
    // row, its sides), so a face is drawn whole or not at all.
    let eye = frame.eye.xyz;
    let high_x = eye.x > x0 + 0.5 * extent_x;
    let high_z = eye.z > z0 + 0.5 * extent_z;
    var faces_eye: bool;
    switch part {
        case 0u: {
            faces_eye = eye.y > on_lattice.y + lift;
        }
        case 1u: {
            faces_eye = select((eye.x < x0), (eye.x > x0 + extent_x), high_x);
        }
        default: {
            faces_eye = select((eye.z < z0), (eye.z > z0 + extent_z), high_z);
        }
    }
    if (!faces_eye) {
        return out;
    }

    var p: vec3<f32>;
    var n: vec3<f32>;
    var uv: vec2<f32>;
    var shade = 1.0;
    switch part {
        case 0u: {
            // The raised face, tiled and shaded as the face itself.
            p = vec3<f32>(x, foot + lift, z);
            n = vec3<f32>(0.0, 1.0, 0.0);
            uv = vec2<f32>(a * extent_z, b * extent_x);
            let ao_width = f32(1u << ao_width_log2);
            let ao_floor_scaled = mix(frame.ambient.z, 1.0, 1.0 - 1.0 / ao_width);
            shade = mix(ao_floor_scaled, 1.0, f32(ao_raw) / 3.0);
        }
        case 1u: {
            // The wall across x on the eye's side: along z by `a`, up by `b`.
            let wx = select(x0, x0 + extent_x, high_x);
            p = vec3<f32>(wx, foot + b * lift, z);
            n = vec3<f32>(select(-1.0, 1.0, high_x), 0.0, 0.0);
            uv = vec2<f32>(a * extent_z, (1.0 - b) * lift);
        }
        default: {
            // The wall across z on the eye's side: along x by `b`, up by `a`.
            let wz = select(z0, z0 + extent_z, high_z);
            p = vec3<f32>(x, foot + a * lift, wz);
            n = vec3<f32>(0.0, 0.0, select(-1.0, 1.0, high_z));
            uv = vec2<f32>(b * extent_x, (1.0 - a) * lift);
        }
    }
    // Every corner a hair out of its box, as `mesh.wgsl` seals its quads
    // (`CRACK_SEAL` of its distance): outward on x and z, down at a wall's
    // foot and up at the top, so the box overlaps the face it stands on.
    let centre = vec3<f32>(x0 + 0.5 * extent_x, foot + 0.5 * lift, z0 + 0.5 * extent_z);
    let world_pos = p + sign(p - centre) * (CRACK_SEAL * distance(p, frame.eye.xyz));

    out.clip_pos = frame.view_proj * vec4<f32>(world_pos, 1.0);
    out.normal = n;
    out.uv = uv;
    out.layer = select(wall_layer, tex_layer, part == 0u);
    out.world_pos = world_pos;
    out.shade = shade;
    return out;
}

@fragment
fn fs_cover(in: VsOut) -> @location(0) vec4<f32> {
    let brightness = face_brightness(
        in.normal,
        frame.sun_dir.xyz,
        frame.ambient.x,
        frame.ambient.y,
        frame.sun_color.w,
    );
    let tex = textureSample(block_textures, block_sampler, in.uv, in.layer).rgb;
    let lit = tex * frame.sun_color.rgb * brightness * in.shade;
    let dist = distance(in.world_pos, frame.eye.xyz);
    let edge = select(0.0, smoothstep(frame.fog.x, frame.fog.y, dist), frame.fog.y > frame.fog.x);
    let fog_amount = max(edge, haze_amount(frame.eye.xyz, in.world_pos, frame.haze, frame.anchor.y));
    return vec4<f32>(mix(lit, frame.fog_color.rgb, fog_amount), 1.0);
}
