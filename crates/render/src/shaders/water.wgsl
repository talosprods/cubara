// The voxel water (issue #341): every node's water faces, translucent, after
// everything opaque. The packed vertex is the opaque mesh's
// (`vertex_decode.wgsl`, prepended with `haze.wgsl` and `face.wgsl` by
// `haze.rs`), so is the light of a face and the haze over it; what differs is
// what a water vertex carries in words 2 and 3 -- its drop, and how its face
// runs -- the share of its light water keeps in the dark, and what leaves the
// fragment stage: a colour with an alpha.
//
// The fragment stage reads no uniform, as `mesh.wgsl`'s does not (the
// occupancy cliff on Apple's tile-based GPU, BENCHMARKS.md's package-4
// footnote): what changes every frame -- the light, the haze, the edge fog
// while it moves, how far the far terrain's join is, how far the water has
// run -- is read in the vertex stage and handed on.
//
// **Two waters.** What stands, a sea or a lake (`vs_main`, `fs_main`), and
// what runs (`vs_runs`, `fs_runs`; `docs/WATER_FLOW.md` 7.3), each in a
// pipeline of its own (`water.rs`), so that a screen of sea pays for nothing
// a river needs. Where the two do the same, it is written once.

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
// tan(30 deg), as in `mesh.wgsl`: half the fixed 60 deg vertical field of view.
const TAN_HALF_FOV: f32 = 0.5773502691896257;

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
// The four patterns of water that runs (`flow_tile.rs`).
@group(3) @binding(1) var flow_tile: texture_2d<f32>;

// What a water vertex has in the frame, running or not.
struct Seen {
    clip_pos: vec4<f32>,
    // How much of the daylight reaches it, 0 to 1, and how far that has turned
    // into the level above's (`water_sky`).
    sky: f32,
    turned: f32,
    haze: f32,
    haze_color: vec3<f32>,
    // How far it is on its way to the far terrain's join, 0 to 1: opaque by
    // there, for the far terrain's water beyond it is (#342), and the two then
    // meet in one colour.
    toward_join: f32,
};

// How much of the daylight reaches a water vertex (`light.wgsl`): word 0, bits
// 24-27, a level. Of water that stands one for the whole face, of the cell it
// looks into; of water that runs the corner's. Water under a roof of rock is as
// dark as the rock.
//
// And it turns into what the level above shows there (bits 28-31) over level
// 0's band, as the land beside it does (`mesh.wgsl`): a pond in a tree's shade
// fades into the open water the level above draws, and does not jump when the
// levels swap. A coarse level's two are the same. How far it has turned is the
// second number: a lamp's light on the water fades by it, for the level above
// draws none (`lamp.wgsl`).
fn water_sky(in: VsIn, origin: vec4<f32>) -> vec2<f32> {
    let own_sky = sky_curve(f32((in.packed0 >> 24u) & 0xFu));
    let parent_sky = sky_curve(f32(in.packed0 >> 28u));
    let on_lattice = origin.xyz + vertex_local_pos(in) * origin.w;
    let metric = morph_metric(on_lattice, node_floor(origin.y), 0u);
    let sky = own_sky + (parent_sky - own_sky) * light_turned(metric);
    return vec2<f32>(sky, light_turned(metric));
}

// A water vertex drawn at `world_pos`, of any water: a lake's and a river's
// top, a sheet's wall, a fall. What is seen of it is `seen_light` of its `sky`
// and of what the hour lays on its face, which the two stages below ask each
// where they can: a lake's face at its corners, for it has one light, and what
// runs at the pixel.
fn seen(in: VsIn, origin: vec4<f32>, world_pos: vec3<f32>) -> Seen {
    let daylight = water_sky(in, origin);
    let sky = daylight.x;
    let d = distance(world_pos, frame.eye.xyz);
    // The edge fog while it moves and the haze, per vertex, as `mesh.wgsl`
    // carries them (issue #491).
    let moving_fog = select(
        0.0,
        smoothstep(frame.fog.x, frame.fog.y, d),
        frame.fog.w > 0.5 && frame.fog.y > frame.fog.x,
    );
    let haze = haze_amount(frame.eye.xyz, world_pos, frame.haze, frame.anchor.y);
    var out: Seen;
    out.clip_pos = frame.view_proj * vec4<f32>(world_pos, 1.0);
    out.sky = sky;
    out.turned = daylight.y;
    out.haze = max(haze * sky, moving_fog);
    out.haze_color = haze_colour(frame.eye.xyz, world_pos);
    out.toward_join = select(
        0.0,
        clamp((d - frame.water.x) / (frame.water.y - frame.water.x), 0.0, 1.0),
        frame.water.y > frame.water.x,
    );
    return out;
}

// Where a water vertex is drawn. Word 2, bits 20-23: how far below its lattice
// point, in sixteenths of a block (`Vertex::with_drop`) -- the surface sits
// under the top of its cell, and so does the upper edge of the sides below it.
// In blocks whatever the node's cell is: a coarse node's sea is where the fine
// one's is.
//
// No crack seal (`face.wgsl`'s `CRACK_SEAL`): a sealed quad overlaps the ones
// beside it, and where two translucent quads overlap the water is drawn twice
// -- a darker line along every seam. A pixel a T-junction loses here shows the
// bed through one pixel of clear water, not the sky.
fn water_pos(in: VsIn, origin: vec4<f32>) -> vec3<f32> {
    let drop = f32((in.packed2 >> 20u) & 0xFu) / 16.0;
    let on_lattice = origin.xyz + vertex_local_pos(in) * origin.w;
    return on_lattice - vec3<f32>(0.0, drop, 0.0);
}

// A fragment's way from the eye: how deep it is into the view, and how much
// longer than that the ray to it is (`mesh.wgsl` has the derivation). From the
// depth and the pixel, never `clip_pos.w`.
struct Ray {
    depth: f32,
    stretch: f32,
};

fn ray_to(clip_pos: vec4<f32>) -> Ray {
    let ndc_x = (clip_pos.x / viewport_width) * 2.0 - 1.0;
    let ndc_y = 1.0 - (clip_pos.y / viewport_height) * 2.0;
    let off_axis_x = ndc_x * TAN_HALF_FOV * aspect;
    let off_axis_y = ndc_y * TAN_HALF_FOV;
    var out: Ray;
    out.depth = depth_a / (clip_pos.z + depth_b);
    out.stretch = sqrt(1.0 + off_axis_x * off_axis_x + off_axis_y * off_axis_y);
    return out;
}

// `lit` through the radial edge fog and the haze, as `mesh.wgsl` has them.
fn hazed(lit: vec3<f32>, ray: Ray, haze: f32, haze_color: vec3<f32>) -> vec3<f32> {
    let radial = ray.depth * ray.stretch;
    let edge = select(0.0, smoothstep(fog_start, fog_end, radial), fog_end > fog_start);
    let uw = 1.0 - exp(-uw_haze * radial);
    let fog_amount = select(max(edge, haze), max(edge, uw), uw_haze > 0.0);
    return mix(lit, haze_color, fog_amount);
}

// How opaque water is by the way the view runs through it: from this fragment
// to what the scene's depth holds behind it, along the ray. Nothing behind (the
// sky, depth 0) is the far plane and so a whole way. Seen from under water what
// is behind the surface is air and says nothing: the vertex's alpha stays
// (`water.rs`'s `alpha_through`).
//
// `share` of that way counts: all of it in water that stands. A river is
// shallow, and where a look along it leaves it again over a fall's lip the way
// behind says nothing about the water.
fn alpha_through(clip_pos: vec4<f32>, ray: Ray, alpha: f32, share: f32) -> f32 {
    let behind = textureLoad(scene_depth, vec2<i32>(clip_pos.xy), 0);
    let behind_depth = depth_a / (behind + depth_b);
    let path = max(behind_depth - ray.depth, 0.0) * ray.stretch * share;
    let deep = mix(water_alpha, 1.0, clamp(path / water_sight, 0.0, 1.0));
    return select(max(alpha, deep), alpha, uw_haze > 0.0);
}

// A water vertex's alpha and the lamp's light on it, in the one number handed
// to the pixel. A lamp reaches the finest level only and its light is gone long
// before the water starts on its way to opaque (`Seen::toward_join`), so a
// vertex never has both, and water no lamp reaches is handed what it always
// was. Straight from corner to corner in either.
fn alpha_or_lamp(toward_join: f32, lamp: f32) -> f32 {
    return mix(water_alpha - lamp, 1.0, toward_join);
}

// And the two again at the pixel: x the alpha, y the lamp's light.
fn alpha_and_lamp(packed: f32) -> vec2<f32> {
    return vec2<f32>(max(packed, water_alpha), max(water_alpha - packed, 0.0));
}

struct WaterOut {
    @builtin(position) clip_pos: vec4<f32>,
    // The face's light, three half floats, as `mesh.wgsl` packs it.
    @location(0) @interpolate(flat) light: vec2<u32>,
    // x: the haze over this vertex (0..1), y: its alpha or the lamp's light on
    // it (`alpha_or_lamp`).
    @location(1) haze_alpha: vec2<f32>,
    @location(2) uv: vec2<f32>,
    // The haze's colour here, as `mesh.wgsl`'s.
    @location(3) haze_color: vec3<f32>,
};

@vertex
fn vs_main(in: VsIn) -> WaterOut {
    let origin = node_origins[vertex_node_index(in)];
    let face = vertex_face(in);
    let at = seen(in, origin, water_pos(in, origin));
    // Towards the join a side of it takes the light of its surface, as the far
    // terrain's water has: there a river's step is no wall but a line across it.
    let hour = mix(water_light(face), water_light(FACE_UP), at.toward_join);
    let light = seen_light(at.sky, hour);
    // A lamp's light on it (`lamp.wgsl`; word 1, as a block's face has it), at
    // each corner of its own: a pond beside a fire grows lighter toward it as
    // its bank does. Water has no shade of its own.
    let lamp = lamp_light(in.packed1, hour, at.sky, 1.0, at.turned);
    var out: WaterOut;
    out.clip_pos = at.clip_pos;
    out.light = vec2<u32>(pack2x16float(light.rg), pack2x16float(vec2<f32>(light.b, 0.0)));
    out.haze_color = at.haze_color;
    out.haze_alpha = vec2<f32>(at.haze, alpha_or_lamp(at.toward_join, lamp));
    let local_pos = vertex_local_pos(in);
    out.uv = vertex_tile(local_pos, face);
    return out;
}

@fragment
fn fs_main(in: WaterOut) -> @location(0) vec4<f32> {
    // Lit in `vs_main` (`face.wgsl`'s `water_light`).
    let light = vec3<f32>(unpack2x16float(in.light.x), unpack2x16float(in.light.y).x);
    let tex = textureSample(block_textures, block_sampler, in.uv, water_layer);
    let ray = ray_to(in.clip_pos);
    let own = alpha_and_lamp(in.haze_alpha.y);
    let color = hazed(tex.rgb * (light + LAMP_COLOUR * own.y), ray, in.haze_alpha.x, in.haze_color);
    return vec4<f32>(color, alpha_through(in.clip_pos, ray, own.x, 1.0));
}

// --- Water that runs -------------------------------------------------------

// How it looks (`cubara_voxel::WaterLook`, which says what each is): the
// speeds four bits each, the slowest lowest.
override flow_speeds: u32 = 0x4321u;
override foam_mix: f32 = 0.75;
override foam_alpha: f32 = 0.85;
override white_from: f32 = 0.5;
override edge_foam: f32 = 0.6;
override edge_wide: f32 = 5.0;
override streaks: f32 = 0.24;
override fall_shade: f32 = 0.5;
override fall_alpha: f32 = 1.0;
override run_alpha: f32 = 0.88;
override strands_alpha: f32 = 0.85;
override mist_alpha: f32 = 0.5;
// The mean colour of the still water's tile, linear: a river is the colour of
// the lake it runs into.
override water_r: f32 = 0.03;
override water_g: f32 = 0.14;
override water_b: f32 = 0.40;

// Over how much of the pattern foam comes up from nothing to whole, so that a
// patch has a pale heart and no hard rim; and mist, which has none at all.
const FOAM_RISE: f32 = 0.28;
const MIST_RISE: f32 = 0.9;

// Which way over the ground each `flow_dir` runs, x and z: 0 stands, 1 to 8
// go round the compass from +x toward +z, 9 falls, and from 10 on it spreads
// from a fall that looks this way. `cubara_voxel::water::FLOW` is this table,
// and says why a diagonal is not quite the root of a half.
const FLOW = array<vec2<f32>, 14>(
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
    vec2<f32>(1.0, 0.0),
    vec2<f32>(0.0, 1.0),
    vec2<f32>(-1.0, 0.0),
    vec2<f32>(0.0, -1.0),
);
const FALLING: u32 = 9u;
// What a face is a sheet of (`cubara_voxel::water::Sheet`).
const WATER: u32 = 0u;
const FALL: u32 = 1u;
const STRANDS: u32 = 2u;
const MIST: u32 = 3u;
// How many blocks the tile is each way (`flow_tile.rs`).
override tile_blocks: f32 = 8.0;

struct RunsOut {
    @builtin(position) clip_pos: vec4<f32>,
    // The hour's light on the face, three half floats, and in the upper half of
    // y the sheet. z and w: how much foam lies against each side and each corner
    // of the cell where ground stands, four bytes each.
    @location(0) @interpolate(flat) light: vec4<u32>,
    // x: the haze over this vertex, y: the alpha still water has here, or the
    // lamp's light on it (`alpha_or_lamp`), z: how much it runs, w: how much
    // foam there is, both 0 to 1.
    @location(1) haze_alpha: vec4<f32>,
    // Where the point is for the tile, in blocks (`on_tile`): over the ground,
    // and how far it is back along any way, for the pattern's two looks.
    @location(2) place: vec4<f32>,
    @location(3) haze_color: vec3<f32>,
    // x and y: where it is over the ground, in cells of the node. z: how much
    // of its opacity water as thin as here has. w: how much of the daylight
    // reaches it, evenly from corner to corner as over the ground beside it: a
    // brook that comes out of a cave shows no edge on each block's border.
    @location(4) cell: vec4<f32>,
    // How much it runs each of the eight ways, 1 to 4 and 5 to 8: all of it one
    // way at a corner, and from one corner to the next the one goes over into
    // the other.
    @location(5) ways: vec4<f32>,
    @location(6) ways_back: vec4<f32>,
};

// How much of its way down water counts beside its way over the ground: at a
// half, what falls shows streaks twice as long and twice as fast as what
// runs, and a slope of one-block steps about what it is.
const DOWN: f32 = 0.5;
// How much of its light a wall of water that runs has from above, once it
// runs: a sheet that hangs over a step is lit nearly as its top is, not as a
// block's side. And the face that looks up (`vertex_decode.wgsl`).
const LEAN: f32 = 0.83;
const FACE_UP: u32 = 2u;
// How much clearer than a lake's the thinnest water is.
const CLEAR: f32 = 0.8;

// Where `place` is on the tile for water that runs `way`, in tiles: x and y
// downstream, for the two looks, z across. The same way at every point of the
// world, so a streak goes on from face to face. And as `place` holds how high
// the point is (`DOWN`), it goes on over an edge and down the wall there.
fn on_tile(place: vec4<f32>, way: vec2<f32>) -> vec3<f32> {
    let across = dot(place.xy, vec2<f32>(-way.y, way.x));
    return vec3<f32>(vec2<f32>(dot(place.xy, way)) - place.zw, across) / tile_blocks;
}

// Where a point `p` of a face that does not run over the ground is, in blocks:
// x is downstream, y across. Every wall of a fall runs down; a wall the water
// passes, its bank's side, runs along.
fn along_and_across(p: vec3<f32>, n: vec3<f32>, flow_dir: u32) -> vec2<f32> {
    if flow_dir != FALLING {
        return vec2<f32>(dot(p.xz, FLOW[flow_dir]), p.y);
    }
    // A falling cell shows a top only for the moment after what fed it is
    // gone, and that has no way to run.
    if n.y != 0.0 {
        return p.xz;
    }
    return vec2<f32>(-p.y, dot(p.xz, n.zx));
}

// How wide a turn round the end of a fall's foot is on the tile, in blocks a
// radian: a streak is there as wide as elsewhere two blocks out, and wider
// further on.
const FAN: f32 = 2.0;

// The same of a point of water that spreads from a fall's foot, `from_foot`
// away from where it comes from (`Vertex::with_from_foot`): x is how far it
// has come, y is along the foot and round its ends. Its streaks are the rays
// the water goes out by.
fn along_and_across_the_foot(p: vec3<f32>, from_foot: vec2<f32>, looks: vec2<f32>) -> vec2<f32> {
    let aside = vec2<f32>(-looks.y, looks.x);
    let turn = atan2(dot(from_foot, aside), dot(from_foot, looks));
    return vec2<f32>(length(from_foot), dot(p.xz - from_foot, aside) + FAN * turn);
}

@vertex
fn vs_runs(in: VsIn) -> RunsOut {
    let origin = node_origins[vertex_node_index(in)];
    let face = vertex_face(in);
    let normal = FACE_NORMALS[face];
    // Word 2: which way and how fast (`Vertex::with_flow`). Word 3: the foam
    // at this corner, its shift in x and z or its way from a fall's foot, how
    // much it runs or a fall's lane, and of the whole face its sheet and what
    // stands beside it (`Vertex::with_foam` and on).
    let speed = (in.packed2 >> 18u) & 0x3u;
    let flow_dir = (in.packed2 >> 24u) & 0xFu;
    let foam = f32((in.packed3 >> 0u) & 0xFu) / 15.0;
    let shift = vec2<f32>(vec2<i32>(vec2<u32>(in.packed3 << 23u, in.packed3 << 18u)) >> vec2<u32>(27u));
    let sheet = (in.packed3 >> 14u) & 0x3u;
    let lane = (in.packed3 >> 16u) & 0xFu;
    let beside = (in.packed3 >> 20u) & 0xFFu;
    let thin = f32((in.packed3 >> 28u) & 0xFu) / 15.0;

    let falls = sheet != WATER;
    let spreads = flow_dir > FALLING;
    let beside_it = select(shift / 16.0, vec2<f32>(0.0), spreads);
    let world_pos = water_pos(in, origin) + vec3<f32>(beside_it.x, 0.0, beside_it.y);
    // Not where it does not run yet: there it is the lake's own wall.
    let leans = sheet == WATER && normal.y == 0.0 && lane > 0u;
    let above = select(0.0, LEAN * min(f32(lane) * 0.5, 1.0), leans);
    let hour = mix(water_light(face), water_light(FACE_UP), above);
    let at = seen(in, origin, world_pos);
    let lamp = lamp_light(in.packed1, hour, at.sky, 1.0, at.turned);

    var out: RunsOut;
    out.clip_pos = at.clip_pos;
    out.haze_color = at.haze_color;
    out.haze_alpha = vec4<f32>(
        at.haze,
        alpha_or_lamp(at.toward_join, lamp),
        select(f32(lane) / 15.0, 1.0, falls),
        foam,
    );

    // The tile goes by twice, the second time at three quarters of the speed,
    // so that patches grow and part on their way and are not carried along
    // like boxes on a belt. Each lane of a fall has a run and a speed of its
    // own. Every speed, and three quarters of it, is a whole number of
    // thirty-seconds of a block a second: in `CLOCK_SECONDS` whole tiles.
    var a_second = f32((flow_speeds >> (4u * speed)) & 0xFu);
    let way = FLOW[flow_dir];
    var on: vec2<f32>;
    if spreads {
        on = along_and_across_the_foot(world_pos, shift / 2.0, way);
    } else {
        on = along_and_across(world_pos, normal, flow_dir);
    }
    if falls {
        on.x += f32(lane) * 2.6875 + f32(sheet) * 3.3125;
        on.y += f32(sheet) * 2.5625;
        a_second += (f32((lane * 5u) & 7u) - 3.0) * 0.125;
    }
    if sheet == MIST {
        // It rises, slowly.
        on.x = -on.x;
        a_second = 0.5;
    }
    let ran = frame.water.z * vec2<f32>(a_second, a_second * 0.75);
    // A top runs over the ground its corners' ways, and so does a wall the
    // water comes over. All else has a place of its own on the tile, and is
    // handed on as ground that runs toward +z.
    let over_ground = flow_dir < FALLING && (normal.y != 0.0 || abs(dot(normal.xz, way)) > 0.5);
    var toward = 3u;
    out.place = vec4<f32>(-on.y, on.x, ran);
    if over_ground {
        toward = flow_dir;
        out.place = vec4<f32>(world_pos.xz, ran + DOWN * world_pos.y);
    }
    let nothing = vec4<f32>(0.0);
    let whole = vec4<f32>(1.0);
    out.ways = select(nothing, whole, vec4<u32>(toward) == vec4<u32>(1u, 2u, 3u, 4u));
    out.ways_back = select(nothing, whole, vec4<u32>(toward) == vec4<u32>(5u, 6u, 7u, 8u));

    // How much foam lies along each side where ground stands. The faster the
    // water the more, and most where it runs against it.
    let against = max(vec4<f32>(-way.x, way.x, -way.y, way.y), vec4<f32>(0.0));
    let stands = vec4<f32>((vec4<u32>(beside) >> vec4<u32>(0u, 1u, 2u, 3u)) & vec4<u32>(1u));
    let sides = stands * (edge_foam * (0.8 + 0.1 * f32(speed)) + 0.45 * against);
    let corners = vec4<f32>((vec4<u32>(beside) >> vec4<u32>(4u, 5u, 6u, 7u)) & vec4<u32>(1u));
    out.light = vec4<u32>(
        pack2x16float(hour.rg),
        pack2x16float(vec2<f32>(hour.b, 0.0)) | (sheet << 16u),
        pack4x8unorm(sides),
        pack4x8unorm(corners * edge_foam),
    );
    out.cell = vec4<f32>(world_pos.xz / origin.w, 1.0 - CLEAR * thin, at.sky);
    return out;
}

@fragment
fn fs_runs(in: RunsOut) -> @location(0) vec4<f32> {
    let hour = vec3<f32>(unpack2x16float(in.light.x), unpack2x16float(in.light.y).x);
    let still = alpha_and_lamp(in.haze_alpha.y);
    let light = seen_light(in.cell.w, hour) + LAMP_COLOUR * still.y;
    let sheet = in.light.y >> 16u;

    // The tile, as each way the water runs here shows it, by its share. Nearly
    // everywhere that is one way. Where it turns, the streaks of the one way
    // come up between those of the other, and none ends on a block's border.
    let right = dpdx(in.place);
    let up = dpdy(in.place);
    var tone = 0.0;
    var pattern = 0.0;
    var grain = 0.0;
    var alone = 0.0;
    for (var i = 0u; i < 8u; i += 1u) {
        let share = select(in.ways_back[i & 3u], in.ways[i & 3u], i < 4u);
        if share < 1.0 / 256.0 {
            continue;
        }
        let way = FLOW[i + 1u];
        let at = on_tile(in.place, way);
        let dx = on_tile(right, way);
        let dy = on_tile(up, way);
        let one = textureSampleGrad(flow_tile, block_sampler, at.xz, dx.xz, dy.xz);
        let beside = at.yz + vec2<f32>(0.3125, 0.53125);
        let two = textureSampleGrad(flow_tile, block_sampler, beside, dx.yz, dy.yz);
        // The higher of two even patterns, squared, is even again.
        let pair = max(one, two);
        let falls = select(pair.y, pair.z, sheet == FALL || sheet == STRANDS);
        let high = select(falls, pair.w, sheet == MIST);
        tone += share * one.x;
        pattern += share * high * high;
        grain += share * max(length(dx.xz), length(dy.xz));
        alone += share * share;
    }
    // The mean of two patterns is a grey. Drawn as far apart again as one of
    // them is, a turn is no calm patch in the stream.
    let apart = inverseSqrt(alone);
    tone = clamp(0.5 + (tone - 0.5) * apart, 0.0, 1.0);
    pattern = clamp(0.5 + (pattern - 0.5) * apart, 0.0, 1.0);

    // Foam along the sides where ground stands, less and less over a few
    // texels: by the texel, as all else is.
    let texel = floor(fract(in.cell.xy) * 16.0) + 0.5;
    let from_side = vec4<f32>(texel.x, 16.0 - texel.x, texel.y, 16.0 - texel.y);
    let near = clamp(1.0 - from_side / edge_wide, vec4<f32>(0.0), vec4<f32>(1.0));
    let sides = unpack4x8unorm(in.light.z) * near;
    let corners = unpack4x8unorm(in.light.w) * min(near.xyxy, near.zzww);
    let edges = max(sides, corners);
    let edge = max(max(edges.x, edges.y), max(edges.z, edges.w));

    // Where the pattern and the foam together pass one. Where there is most
    // it breaks, white, in threads as thin as the streaks. From where a texel
    // is under a pixel the mean of the same: a sample there is a mean of
    // texels already, and a mean seldom passes anything.
    let amount = max(in.haze_alpha.w, edge);
    let over = pattern + amount - 1.0;
    let rise = select(FOAM_RISE, MIST_RISE, sheet == MIST);
    let far = clamp((log2(grain * tile_blocks * 16.0) - 1.0) / 1.5, 0.0, 1.0);
    let mean = select(amount - rise * 0.5, amount * amount / (2.0 * rise), amount < rise);
    let foam = mix(clamp(over / rise, 0.0, 1.0), mean, far);
    let past = max(amount - white_from + 1.0 / 6.0, 0.0);
    let white = mix(
        clamp((over + (tone - 0.5) * 0.5 - white_from) * 6.0, 0.0, 1.0),
        select(past * past, past - 0.25, past > 0.5),
        far,
    );

    // The more it runs the darker it is, and the more opaque; its streaks are
    // whole as soon as it runs at all.
    let run = in.haze_alpha.z;
    let streaked = 1.0 + streaks * min(run * 4.0, 1.0) * (mix(tone, 0.5, far) * 2.0 - 1.0);
    let water = vec3<f32>(water_r, water_g, water_b) * (streaked * mix(1.0, fall_shade, run));
    // Strands and mist are foam and nothing else. Water that is white has all
    // its foam, so what is blue is the rest of it: from near, and in the mean.
    let bare = sheet == STRANDS || sheet == MIST;
    let blue = select(max(foam - white, 0.0) * foam_mix, 1.0 - white, bare);
    let foamy = water * (1.0 - white - blue) + FOAM_COLOUR * blue + WHITE * white;

    let ray = ray_to(in.clip_pos);
    let color = hazed(foamy * light, ray, in.haze_alpha.x, in.haze_color);
    let through = alpha_through(in.clip_pos, ray, still.x, 1.0 - run);
    // What runs does not ask how far behind it the ground is: under a sheet that
    // slants that jumps by a block at every step, and drew the steps. It is as
    // dense as `run_alpha` all over, and clear only where it is thin. Where it
    // still barely runs it comes to that from a lake's own, so no line shows.
    // From under water the vertex's own alpha stays (`alpha_through`).
    let steady = select(clamp(run * 15.0 / 2.0, 0.0, 1.0), 0.0, uw_haze > 0.0);
    let own = mix(through, max(still.x, run_alpha), steady);
    let body = select(mix(own, max(own, fall_alpha), run) * in.cell.z, 0.0, bare);
    var foams = select(foam_alpha, strands_alpha, sheet == STRANDS);
    foams = select(foams, mist_alpha, sheet == MIST);
    return vec4<f32>(color, max(body, foam * foams));
}
