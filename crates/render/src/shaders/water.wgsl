// The voxel water (issue #341): every node's water faces, translucent, after
// everything opaque. The packed vertex is the opaque mesh's
// (`vertex_decode.wgsl`, prepended with `haze.wgsl` and `face.wgsl` by
// `haze.rs`), so is the light of a face and the haze over it; what differs is
// what a water vertex carries in word 2 -- its drop, and how its face runs --
// the share of its light water keeps in the dark, and what leaves the
// fragment stage: a colour with an alpha.
//
// The fragment stage reads no uniform, as `mesh.wgsl`'s does not (the
// occupancy cliff on Apple's tile-based GPU, BENCHMARKS.md's package-4
// footnote): what changes every frame -- the light, the haze, the edge fog
// while it moves, how far the far terrain's join is, how far the water has
// run -- is read in the vertex stage and handed on.
//
// **Water that runs** (`docs/WATER_FLOW.md` 7.3) wears a tile of its own,
// placed by where the water is in the world and moved downstream by the
// clock, so that cells that run one way show one unbroken pattern. There is
// one such tile for each foam, and its alpha is where the foam lies. How a
// face runs is the same on its four corners: it rides in the bits the light
// leaves free, and nothing more crosses to the fragment stage than for a sea.

// `mesh.wgsl`'s fog and viewport constants, by the same names and from the
// same list (`render.rs`'s `mesh_pipeline_constants`), less the one water has
// no use for: it has no ambient occlusion, so no `ao_floor`.
override fog_start: f32 = 0.0;
override fog_end: f32 = 0.0;
override depth_a: f32 = 0.1000050002500125;
override depth_b: f32 = 5.000250012500625e-05;
override viewport_width: f32 = 1920.0;
override viewport_height: f32 = 1080.0;
override aspect: f32 = 1.7777777777777777;
// The water block's layer of the block texture array. A constant of the
// pipeline, not a field of the vertex: a water vertex's own layer field is
// left for the ice of #371 (`docs/PHASE3_ARCHITECTURE.md` §5).
override water_layer: u32 = 0u;
// How much of what is behind it near water hides (`water.rs`'s
// `WATER_ALPHA`).
override water_alpha: f32 = 0.65;
// How far the view runs through water before it is whole (`water.rs`'s
// `UNDER_WATER_SIGHT`, `path_alpha`).
override water_sight: f32 = 48.0;
// The haze of the eye in water per fragment, as `mesh.wgsl`'s.
override uw_haze: f32 = 0.0;
// How moving water looks (`cubara_voxel::WaterLook`): the layer of its tile,
// and of the first of the three foam is drawn with; how many blocks a second
// each of the four speeds runs, four bits each from the lowest; how white and
// how opaque foam is; and how opaque one face of a fall is, or 0 for the
// sea's rule there too.
override flow_layer: u32 = 0u;
override foam_layer: u32 = 0u;
override flow_speeds: u32 = 0x4321u;
override foam_mix: f32 = 0.6;
override foam_alpha: f32 = 0.9;
override fall_alpha: f32 = 0.65;
// Foam's own colour, linear: white, a little toward the sky's blue. Chosen.
const FOAM_COLOUR: vec3<f32> = vec3<f32>(0.92, 0.96, 1.0);
// tan(30 deg), as in `mesh.wgsl`: half the fixed 60 deg vertical field of view.
const TAN_HALF_FOV: f32 = 0.5773502691896257;

// Which way over the ground each `flow_dir` runs, x and z: 0 stands, 1 to 8
// go round the compass from +x toward +z, 9 falls. `cubara_voxel::water::FLOW`
// is this table, and says why a diagonal is not quite the root of a half.
const FLOW = array<vec2<f32>, 10>(
    vec2<f32>(0.0, 0.0),
    vec2<f32>(1.0, 0.0),
    vec2<f32>(0.70703125, 0.70703125),
    vec2<f32>(0.0, 1.0),
    vec2<f32>(-0.70703125, 0.70703125),
    vec2<f32>(-1.0, 0.0),
    vec2<f32>(-0.70703125, -0.70703125),
    vec2<f32>(0.0, -1.0),
    vec2<f32>(0.70703125, -0.70703125),
    vec2<f32>(0.0, 0.0),
);
const FALLING: u32 = 9u;

// The water arena's own origins (`water.rs`): a node's water is placed by
// the node's corner, like its blocks, but through this arena's slots -- a
// node of nothing but water has no slot in the other, and a node sliding
// into place (issue #380) lowers its blocks, not the sea.
@group(1) @binding(0) var<storage, read> node_origins: array<vec4<f32>>;

@group(2) @binding(0) var block_textures: texture_2d_array<f32>;
@group(2) @binding(1) var block_sampler: sampler;

// The scene's depth, as the opaque pass left it: the water pass attaches it
// read-only, so it can be bound here too. What is behind a water fragment is
// what the way through the water is measured to (`water.rs`'s `view_path`).
@group(3) @binding(0) var scene_depth: texture_depth_2d;

struct WaterOut {
    @builtin(position) clip_pos: vec4<f32>,
    // The face's light, three half floats, as `mesh.wgsl` packs it; and in
    // the upper half of y, which that leaves free, the layer of the face's
    // tile (12 bits), whether there is foam on it (1) and whether it takes a
    // fall's opacity (1).
    @location(0) @interpolate(flat) light: vec2<u32>,
    // x: the haze over this vertex (0..1), y: its alpha.
    @location(1) haze_alpha: vec2<f32>,
    @location(2) uv: vec2<f32>,
    // The haze's colour here, as `mesh.wgsl`'s.
    @location(3) haze_color: vec3<f32>,
};

// Where a point `p` of a face that runs is on the tile, `ran` tiles after the
// clock began: x is downstream, along the tile's streaks. A top runs over the
// ground its own way. A wall the water comes over runs down, and so does every
// wall of a fall; a wall the water passes, its bank's side, runs along.
fn running_tile(p: vec3<f32>, n: vec3<f32>, flow_dir: u32, ran: f32) -> vec2<f32> {
    let way = FLOW[flow_dir];
    if n.y != 0.0 {
        // A falling cell shows a top only for the moment after what fed it
        // is gone, and that has no way to run.
        if flow_dir == FALLING {
            return p.xz;
        }
        return vec2<f32>(dot(p.xz, way) - ran, dot(p.xz, vec2<f32>(-way.y, way.x)));
    }
    if flow_dir == FALLING || abs(dot(n.xz, way)) > 0.5 {
        return vec2<f32>(-p.y - ran, dot(p.xz, n.zx));
    }
    return vec2<f32>(dot(p.xz, way) - ran, p.y);
}

@vertex
fn vs_main(in: VsIn) -> WaterOut {
    let face = vertex_face(in);
    let origin = node_origins[vertex_node_index(in)];
    // word 2, bits 20-23: how far below its lattice point this vertex is
    // drawn, in sixteenths of a block (`Vertex::with_drop`) -- the surface
    // sits under the top of its cell, and so does the upper edge of the
    // sides below it. In blocks whatever the node's cell is: a coarse node's
    // sea is where the fine one's is.
    let drop = f32((in.packed2 >> 20u) & 0xFu) / 16.0;
    // And how its face runs: `Vertex::with_foam`, `with_flow`, `with_push`.
    let foam = (in.packed2 >> 16u) & 0x3u;
    let speed = (in.packed2 >> 18u) & 0x3u;
    let flow_dir = (in.packed2 >> 24u) & 0xFu;
    let push = f32((in.packed2 >> 28u) & 0x1u) / 16.0;
    let local_pos = vertex_local_pos(in);
    let on_lattice = origin.xyz + local_pos * origin.w;
    // No crack seal (`face.wgsl`'s `CRACK_SEAL`): a sealed quad overlaps the
    // ones beside it, and where two translucent quads overlap the water is
    // drawn twice -- a darker line along every seam. A pixel a T-junction
    // loses here shows the bed through one pixel of clear water, not the sky.
    let normal = FACE_NORMALS[face];
    let world_pos = on_lattice - vec3<f32>(0.0, drop, 0.0) + normal * push;

    let d = distance(world_pos, frame.eye.xyz);
    // The edge fog while it moves and the haze, per vertex, as `mesh.wgsl`
    // carries them (issue #491).
    let moving_fog = select(
        0.0,
        smoothstep(frame.fog.x, frame.fog.y, d),
        frame.fog.w > 0.5 && frame.fog.y > frame.fog.x,
    );
    let haze = haze_amount(frame.eye.xyz, world_pos, frame.haze, frame.anchor.y);
    // Opaque by the join: the far terrain's water beyond it is (#342), and
    // the two then meet in one colour.
    let toward_join = select(
        0.0,
        clamp((d - frame.water.x) / (frame.water.y - frame.water.x), 0.0, 1.0),
        frame.water.y > frame.water.x,
    );

    var out: WaterOut;
    out.clip_pos = frame.view_proj * vec4<f32>(world_pos, 1.0);
    // In the dark water keeps less of it: no lake outshines the sky over it.
    // The daylight of the cell the face looks into (`light.wgsl`; word 0,
    // bits 24-27): one level for the whole face, so it goes into the face's
    // light here. Water under a roof of rock is as dark as the rock.
    let hour_light = face_light(normal);
    // And it turns into what the level above shows there (bits 28-31) over
    // level 0's band, as the land beside it does (`mesh.wgsl`): a pond in a
    // tree's shade fades into the open water the level above draws, and
    // does not jump when the levels swap. A coarse level's two are the same.
    let own_sky = sky_curve(f32((in.packed0 >> 24u) & 0xFu));
    let parent_sky = sky_curve(f32(in.packed0 >> 28u));
    let turned = morph_factor(on_lattice, node_floor(origin.y), 0u);
    let sky = own_sky + (parent_sky - own_sky) * turned;
    // A lamp's light on it (`lamp.wgsl`; word 1, as a block's face has it),
    // added to the face's light for the same reason: a pond beside a fire is
    // lit by it as its bank is. Water has no shade of its own, and the light
    // fades out over level 0's band as the land's beside it does: the level
    // above draws no lamp. With no lamp near this adds exactly 0.
    let lamp = lamp_light(in.packed1, hour_light, sky, 1.0, turned);
    let light = hour_light * (frame.zenith.w * seen_light(sky, hour_light)) + LAMP_COLOUR * lamp;
    // A sheet of falling water is as opaque whatever stands behind it: its
    // sides take their own opacity and not the way through to the bed.
    let sheet = flow_dir == FALLING && normal.y == 0.0 && fall_alpha > 0.0;
    let moving = select(water_layer, flow_layer, flow_dir != 0u);
    let layer = select(moving, foam_layer + foam - 1u, foam != 0u);
    let runs = layer | (u32(foam != 0u) << 12u) | (u32(sheet) << 13u);
    out.light = vec2<u32>(
        pack2x16float(light.rg),
        pack2x16float(vec2<f32>(light.b, 0.0)) | (runs << 16u),
    );
    out.haze_color = haze_colour(frame.eye.xyz, world_pos);
    let near_alpha = select(water_alpha, fall_alpha, sheet);
    out.haze_alpha = vec2<f32>(max(haze * sky, moving_fog), mix(near_alpha, 1.0, toward_join));
    out.uv = vertex_tile(local_pos, face);
    if flow_dir != 0u {
        let a_second = f32((flow_speeds >> (4u * speed)) & 0xFu);
        out.uv = running_tile(world_pos, normal, flow_dir, frame.water.z * a_second);
    }
    return out;
}

@fragment
fn fs_main(in: WaterOut) -> @location(0) vec4<f32> {
    // Lit as a block's face is (`face.wgsl`), in `vs_main`.
    let light = vec3<f32>(unpack2x16float(in.light.x), unpack2x16float(in.light.y).x);
    let runs = in.light.y >> 16u;
    let tex = textureSample(block_textures, block_sampler, in.uv, runs & 0xFFFu);
    // Foam where the tile's alpha says, linear in it: a mip is a mean, so the
    // share of white is the same from any distance.
    let foam = f32((runs >> 12u) & 0x1u) * tex.a;
    let lit = mix(tex.rgb, FOAM_COLOUR, foam * foam_mix) * light;

    // The radial edge fog, as `mesh.wgsl` works it out (the derivation is
    // there): from the depth and the pixel, never `clip_pos.w`.
    let view_depth = depth_a / (in.clip_pos.z + depth_b);
    let ndc_x = (in.clip_pos.x / viewport_width) * 2.0 - 1.0;
    let ndc_y = 1.0 - (in.clip_pos.y / viewport_height) * 2.0;
    let off_axis_x = ndc_x * TAN_HALF_FOV * aspect;
    let off_axis_y = ndc_y * TAN_HALF_FOV;
    let radial = view_depth * sqrt(1.0 + off_axis_x * off_axis_x + off_axis_y * off_axis_y);
    let edge = select(0.0, smoothstep(fog_start, fog_end, radial), fog_end > fog_start);
    let uw = 1.0 - exp(-uw_haze * radial);
    let fog_amount = select(max(edge, in.haze_alpha.x), max(edge, uw), uw_haze > 0.0);
    let color = mix(lit, in.haze_color, fog_amount);

    // The way the view runs through the water: from this fragment to what
    // the scene's depth holds behind it, along the ray. Nothing behind (the
    // sky, depth 0) is the far plane and so a whole way. Seen from under
    // water what is behind the surface is air and says nothing: the vertex's
    // alpha stays (`water.rs`'s `alpha_through`). Nor does it say anything of
    // a sheet of falling water, which is a block thick over whatever is there.
    let behind = textureLoad(scene_depth, vec2<i32>(in.clip_pos.xy), 0);
    let behind_depth = depth_a / (behind + depth_b);
    let ray_scale = sqrt(1.0 + off_axis_x * off_axis_x + off_axis_y * off_axis_y);
    let path = max(behind_depth - view_depth, 0.0) * ray_scale;
    let deep = mix(water_alpha, 1.0, clamp(path / water_sight, 0.0, 1.0));
    let own = uw_haze > 0.0 || (runs >> 13u) != 0u;
    let alpha = select(max(in.haze_alpha.y, deep), in.haze_alpha.y, own);
    return vec4<f32>(color, max(alpha, foam * foam_alpha));
}
