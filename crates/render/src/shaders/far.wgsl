// The far terrain (`docs/PROPOSAL_FAR_VIEW.md` §3.2): beyond the voxel rings,
// the land as a height field -- drawn as the blocks it is made of (issue
// #422). Every face is a flat top at a whole number of blocks or a vertical
// wall exactly as tall as the step between two tops (`cubara_world::far::
// mesh`), flat-shaded with the light a voxel face of the same normal gets
// (`face.wgsl`, shared with `mesh.wgsl`).
//
// **Shared corners.** The far pass is bound by the vertices the GPU shades,
// so a quad is four of them: the corners of its top, at its height. The
// walls between neighbouring quads stand between those corners (`far.rs`'s
// `patch_indices`, an index list a patch) and need none of their own; only
// the walls on a patch's edge, which hang a skirt, have a vertex under each
// corner of the edge.
//
// There is no vertex buffer. A patch's quads are `SLOT_WORDS` words in a
// storage buffer (`far.rs`'s `dense_patch`); an instance is one patch -- its
// slot -- and a vertex index one of its vertices (`far.rs`'s `PatchVertex`).
//
// **How a face gets one colour from shared corners.** A corner knows two
// things: its own quad's top, and the wall on one side of its quad
// (`far.rs`'s `CORNER_SIDES`). It hands on the top's colour interpolated --
// all of a top's corners are its own quad's, so across a top that is one
// colour -- and the wall's colour flat: every triangle of a wall starts at
// a corner that speaks for that wall, and a flat varying is the first
// vertex's. Which of the two a pixel shows is read off its height: a top is
// at the height of the corner its triangle started at, all over; a wall is
// not, but for a hair's breadth along its own edge (`TOP_EPS`).

// Same `Frame` the other pipelines bind (`render.rs`'s `FrameUniform`): one sun,
// one fog, one camera.
struct Frame {
    view_proj: mat4x4<f32>,
    eye: vec4<f32>,
    sun_dir: vec4<f32>,
    sun_color: vec4<f32>,
    ambient: vec4<f32>,
    fog_color: vec4<f32>,
    fog: vec4<f32>,
    haze: vec4<f32>,
    // The render anchor (issue #379): every position in this shader, `eye`
    // included, is relative to it. A vertex's height is the exception --
    // absolute, so `vs_main` subtracts `anchor.y` -- and the height haze
    // wants it back.
    anchor: vec4<f32>,
};

// One patch: its lowest corner (relative to the render anchor, issue #379),
// the width of one quad, and how far the walls on its edge hang below the
// step they show, all in blocks.
struct Patch {
    origin: vec2<f32>,
    quad: f32,
    skirt: f32,
};

struct Params {
    // The box the voxel rings draw themselves: nothing here is drawn inside
    // it. Relative to the render anchor, like every position here.
    // `hole_min.w`: the height vertices hidden inside it are sent to.
    hole_min: vec4<f32>,
    hole_max: vec4<f32>,
    // What the ground is made of, in linear light (`aggregate::Materials`):
    // the top of the surface block, its side, the soil and the stone beneath.
    top_color: vec4<f32>,
    // `w`: how many blocks of soil lie between the surface block and stone.
    side_color: vec4<f32>,
    soil_color: vec4<f32>,
    stone_color: vec4<f32>,
};

@group(0) @binding(0) var<uniform> frame: Frame;
@group(1) @binding(0) var<storage, read> patches: array<Patch>;
@group(1) @binding(1) var<uniform> params: Params;
// Every held patch's quads (`far.rs`'s `dense_patch`), `SLOT_WORDS` a patch.
@group(1) @binding(2) var<storage, read> cells: array<u32>;

const QUADS: i32 = 32;
const QUADS_U: u32 = 32u;
// `far.rs`'s `FAR_CELL_VERTICES`, `FAR_CELL_WORDS`, `FAR_SLOT_WORDS`,
// `FAR_EDGE_CORNERS` and where in a slot the edge vertices' heights start
// (`EDGE_AT`).
const CELL_VERTICES: u32 = 4096u;
const CELL_WORDS: u32 = 6u;
const SLOT_WORDS: u32 = 6276u;
const EDGE_AT: u32 = 6144u;
const EDGE_CORNERS: u32 = 33u;

// How near its triangle's first corner's height a pixel must be to be a
// top's: `TOP_EPS` blocks, or `TOP_EPS_OF` of that height where that is
// more -- what an interpolated height can be out by (`far.rs`'s `TOP_EPS`).
// A wall is a whole number of blocks tall, so a strip this wide along its
// edge is all of it that is taken for a top, and shows the top beside it.
const TOP_EPS: f32 = 0.00390625;
const TOP_EPS_OF: f32 = 0.0000038146973;

// `far.rs`'s `FarDir`, in its order.
const DIR_TOP: u32 = 0u;
const DIR_POS_X: u32 = 1u;
const DIR_NEG_X: u32 = 2u;
const DIR_POS_Z: u32 = 3u;
const DIR_NEG_Z: u32 = 4u;
const FACE_NORMALS = array<vec3<f32>, 5>(
    vec3<f32>(0.0, 1.0, 0.0),
    vec3<f32>(1.0, 0.0, 0.0),
    vec3<f32>(-1.0, 0.0, 0.0),
    vec3<f32>(0.0, 0.0, 1.0),
    vec3<f32>(0.0, 0.0, -1.0),
);

struct VertexOut {
    @builtin(position) clip_pos: vec4<f32>,
    // `rgb`: the top of this corner's quad, lit and fogged. `a`: the height
    // the corner stands at, in blocks.
    @location(0) top: vec4<f32>,
    // `rgb`: the wall this corner speaks for, lit. `a`: the same height.
    // The first vertex's, for the whole triangle.
    @location(1) @interpolate(flat) wall: vec4<f32>,
    // How much of the fog the pixel is in, worked out per vertex.
    @location(2) fog: f32,
};

@vertex
fn vs_main(
    @builtin(vertex_index) vertex: u32,
    @builtin(instance_index) slot: u32,
) -> VertexOut {
    let base = slot * SLOT_WORDS;
    let tile = patches[slot];
    // Which grid corner this is, whose it is and which of that quad's sides
    // it speaks for (`far.rs`'s `PatchVertex::of`, which a test holds to
    // these lines): the first `CELL_VERTICES` are the corners of the quads'
    // tops, bit 0 of the corner the high end of x and bit 1 of z; then one
    // under every grid corner along each edge, for the walls that hang
    // there.
    var ci: u32;
    var cj: u32;
    var i: i32;
    var j: i32;
    var side: u32;
    var hangs = false;
    var foot = 0u;
    if vertex < CELL_VERTICES {
        let cell = vertex / 4u;
        side = vertex % 4u;
        ci = cell % QUADS_U;
        cj = cell / QUADS_U;
        i = i32(ci + (side & 1u));
        j = i32(cj + (side >> 1u));
    } else {
        let n = vertex - CELL_VERTICES;
        let edge = n / EDGE_CORNERS;
        let k = n % EDGE_CORNERS;
        hangs = true;
        foot = cells[base + EDGE_AT + n];
        // The quad before this corner along the edge, and the one after.
        let before = max(k, 1u) - 1u;
        let after = min(k, QUADS_U - 1u);
        if edge == 0u {
            ci = 0u;
            cj = after;
            i = 0;
            j = i32(k);
            side = 2u;
        } else if edge == 1u {
            ci = QUADS_U - 1u;
            cj = before;
            i = QUADS;
            j = i32(k);
            side = 1u;
        } else if edge == 2u {
            ci = before;
            cj = 0u;
            i = i32(k);
            j = 0;
            side = 0u;
        } else {
            ci = after;
            cj = QUADS_U - 1u;
            i = i32(k);
            j = QUADS;
            side = 3u;
        }
    }
    // Which corner of its quad's footprint it is at or under.
    let corner = u32(i - i32(ci)) | (u32(j - i32(cj)) << 1u);
    let record = base + (cj * QUADS_U + ci) * CELL_WORDS;
    let word0 = cells[record];
    // The heights are absolute world heights; every other position here is
    // relative to the render anchor, so the anchor's y comes off here -- the
    // eye, the hole and the voxels are all measured from it (issue #379,
    // review finding B1).
    var y = f32(i32(word0 & 0x3FFFFu) - 131072) - frame.anchor.y;
    if hangs {
        // The foot of the walls that meet under this corner of the edge,
        // and the patch's skirt below that.
        y = f32(i32(foot & 0x3FFFFu) - 131072) - frame.anchor.y - tile.skirt;
    }
    var world = vec3<f32>(
        tile.origin.x + f32(i) * tile.quad,
        y,
        tile.origin.y + f32(j) * tile.quad,
    );
    // Inside the voxels' box, the ground is theirs, and nothing of this is
    // seen there. The box's sides fall on chunk edges and a corner that
    // touches one is a single quad deep (`cubara_world::far::JOIN_GRID`). No
    // fragment is ever discarded (on a tile-based GPU a discard turns off
    // hidden-surface removal for the whole pipeline); it is all done by
    // moving vertices.
    if all(world > params.hole_min.xyz) && all(world < params.hole_max.xyz) {
        // A corner strictly inside the box (`far::join` is this rule, and
        // its tests say why). A wall stands between corners, so it follows
        // them.
        // How many quads to the nearest side of the box along each axis, as
        // a step in the grid: negative towards the low side.
        let lo = (world.xz - params.hole_min.xz) / tile.quad;
        let hi = (params.hole_max.xz - world.xz) / tile.quad;
        let step = vec2<i32>(round(select(-lo, hi, hi < lo)));
        let ti = i + step.x;
        let tj = j + step.y;
        // The first ring inside becomes a skirt: it drops straight down from
        // the corner on the box's side next to it, as far as the patch's own
        // skirt does. That closes the seam to the voxels, as the wall on the
        // edge of a patch that ends on the box's side already does.
        // Only along an axis where the corner's own quad touches the side: a
        // quad's far end is hidden (`far.rs`'s `join` says why).
        let towards_x = (step.x < 0) == ((corner & 1u) != 0u);
        let towards_z = (step.y < 0) == ((corner & 2u) != 0u);
        let snap_x = abs(step.x) == 1 && towards_x && ti >= 0 && ti <= QUADS;
        let snap_z = abs(step.y) == 1 && towards_z && tj >= 0 && tj <= QUADS;
        if snap_x || snap_z {
            i = select(i, ti, snap_x);
            j = select(j, tj, snap_z);
            world = vec3<f32>(
                tile.origin.x + f32(i) * tile.quad,
                y - tile.skirt,
                tile.origin.y + f32(j) * tile.quad,
            );
        } else {
            // Everything deeper goes where the eye sees only its underside,
            // which is culled: above the box for an eye inside it with all
            // the ground above the box's floor, and under it otherwise
            // (`far::hidden_height`, which is worked out once a frame on the
            // CPU because it needs to know the ground). Sinking it under the
            // box whatever the eye, as this used to, hung a wall from the
            // surface to the box's floor a kilometre away on every side: the
            // owner's curtain underground (issue #424).
            world.y = params.hole_min.w;
        }
    }
    // No corner is moved to seal a crack, as `mesh.wgsl`'s are: every edge
    // in a patch is shared end to end by the faces that meet on it
    // (`far.rs`'s `patch_indices`), from vertices that come out of these
    // lines bit for bit alike wherever they stand on the same spot, and
    // between two patches the walls on their edges overlap.

    var out: VertexOut;
    out.clip_pos = frame.view_proj * vec4<f32>(world, 1.0);
    let fog = fog_amount(world);
    // What this corner knows: its quad's top, and the wall on one side.
    let top = lit(
        face_colour(DIR_TOP, cells[record + 1u]) * face_open(word0 >> 18u),
        FACE_NORMALS[DIR_TOP],
    );
    out.top = vec4<f32>(mix(top, frame.fog_color.rgb, fog), y);
    let wall = cells[record + 2u + side];
    let dir = (wall >> 24u) & 0x7u;
    out.wall = vec4<f32>(
        lit(face_colour(dir, wall) * face_open(wall >> 16u), FACE_NORMALS[dir]),
        y,
    );
    out.fog = fog;
    return out;
}

// ---------------------------------------------------------------------------
// What a face shows. `far.rs`'s `face_colour` and `face_open` are the CPU's
// form of these two.
// ---------------------------------------------------------------------------

// **The one place a face's colour is decided** (the seam issue #422 asks
// for): the mix of the surface block, soil and stone the low two bytes of
// `word` carry -- the surface block's side on a wall, its top on a top. A
// wall's mix is what level 0's risers facing its way are made of (issue #423
// decision 2); a top's is the surface block, or the floor of a pit level 0
// shows from above there (`WorldGen::top_layer`).
fn face_colour(dir: u32, word: u32) -> vec3<f32> {
    let surface = f32(word & 0xFFu) / 255.0;
    let soil = f32((word >> 8u) & 0xFFu) / 255.0;
    let shown = select(params.side_color.rgb, params.top_color.rgb, dir == DIR_TOP);
    return shown * surface + params.soil_color.rgb * soil
        + params.stone_color.rgb * (1.0 - surface - soil);
}

// How much of its light a face keeps: `mesh.wgsl`'s ambient occlusion,
// `mix(ao_floor, 1, open)`, for a face as open as level 0's are on average
// over the same ground. `bits`: its openness in 255ths, in the low byte.
fn face_open(bits: u32) -> f32 {
    let open = f32(bits & 0xFFu) / 255.0;
    return mix(frame.ambient.z, 1.0, open);
}

// A face of colour `colour` and normal `n`: lit as `mesh.wgsl` lights a
// block face (`face.wgsl`'s `face_brightness`, with the terms `mesh.wgsl`
// gets as pipeline constants read from the frame here -- both are
// `Lighting`'s), without texture or ambient occlusion.
fn lit(colour: vec3<f32>, n: vec3<f32>) -> vec3<f32> {
    let brightness = face_brightness(
        n,
        frame.sun_dir.xyz,
        frame.ambient.x,
        frame.ambient.y,
        frame.sun_color.w,
    );
    return colour * frame.sun_color.rgb * brightness;
}

// The fog a point is in: distance fog, or the height haze if that is more.
fn fog_amount(p: vec3<f32>) -> f32 {
    let dist = distance(p, frame.eye.xyz);
    let edge = select(0.0, smoothstep(frame.fog.x, frame.fog.y, dist), frame.fog.y > frame.fog.x);
    return max(edge, haze_amount(frame.eye.xyz, p, frame.haze, frame.anchor.y));
}

@fragment
fn fs_main(in: VertexOut) -> @location(0) vec4<f32> {
    // A top is at the height of the corner its triangle started at, all
    // over; a wall leaves it.
    let near = max(TOP_EPS, abs(in.wall.a) * TOP_EPS_OF);
    let on_top = abs(in.top.a - in.wall.a) < near;
    let wall = mix(in.wall.rgb, frame.fog_color.rgb, in.fog);
    return vec4<f32>(select(wall, in.top.rgb, on_top), 1.0);
}
