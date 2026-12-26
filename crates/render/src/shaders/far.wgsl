// The far terrain (`docs/PROPOSAL_FAR_VIEW.md` §3.2): beyond the voxel rings,
// the land as a height field -- drawn as the blocks it is made of (issue
// #422). Every face is a flat top at a whole number of blocks or a vertical
// wall exactly as tall as the step between two tops (`cubara_world::far::
// mesh`), flat-shaded with the light a voxel face of the same normal gets
// (`face.wgsl`, shared with `mesh.wgsl`).
//
// There is no vertex buffer. A face is three packed words (12 bytes) in a storage buffer
// (`far.rs`'s `FarFace::pack`); an instance is one run of a patch's faces --
// those that can face the eye -- and a vertex index is a face of the run and
// one of its four corners. Runs are drawn by size class, one draw a class,
// each run padded to the class's size with zero-area faces: at most 17 draws
// for the whole far terrain, whatever its size.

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
    // What the ground is made of, in linear light (`aggregate::Materials`): the
    // plain stone under it. What lies on that is `ground_top` and on, below.
    stone_color: vec4<f32>,
    // What a face of water shows (issue #342): the mean of the texture the
    // voxels' water wears.
    water_color: vec4<f32>,
    // What the stone of a face of coloured rock shows, by colour
    // (`cubara_voxel::rock::ROCKS`): the means of the textures the voxels'
    // rock wears. After them a wood's colours (`far.rs`'s `WOODS`).
    rock_color: array<vec4<f32>, 73>,
    // The mean of all rock, of which a face of rock has its share.
    rock_mean: vec4<f32>,
    // What a top shows of the trees not drawn one by one (issue #433 item 1,
    // `far_trees.rs`'s `TintGpu`): `.x` the trunk heights in use, `.yzw` the
    // fade (`fade.wgsl`); per height its density where every column may grow
    // a tree and its stand-in's height; per height and direction (+X -X +Y
    // +Z -Z) the stand-in's area times colour (`.w` the area) and area times
    // colour times openness.
    tree_fade: vec4<f32>,
    // `.x` 1: measured from straight above (`far_trees.rs`'s `TintView`);
    // `.y` the distance within which every trunk height is drawn whole.
    tree_view: vec4<f32>,
    tree_height: array<vec4<f32>, 8>,
    tree_colour: array<array<vec4<f32>, 5>, 8>,
    tree_open: array<array<vec4<f32>, 5>, 8>,
    // **Each ground a face may wear, by its number** (`far.rs`'s `FarGrounds`):
    // the colour of its surface block from above and from the side, and of the
    // blocks under it. `.w` of the first: how many times the trees of the land's
    // own grass stand on it.
    ground_top: array<vec4<f32>, 32>,
    ground_side: array<vec4<f32>, 32>,
    ground_soil: array<vec4<f32>, 32>,
};

@group(1) @binding(0) var<storage, read> patches: array<Patch>;
@group(1) @binding(1) var<uniform> params: Params;
@group(1) @binding(2) var<storage, read> faces: array<Face>;
@group(1) @binding(3) var<storage, read> runs: array<Run>;

// One face, packed (`far.rs`'s `FarFace::pack`).
struct Face {
    // i0:6 j0:6 i1:6 j1:6 dir:3 border:1 kind:4
    word0: u32,
    // top + 8192 : 14, rise : 13, ground : 5; a top has no rise, and in its place
    // how much of the mean of all is in its rock, in 31sts
    word1: u32,
    // surface:8 soil:8 open:8 trees:8, each in 255ths; a wall has no trees, and in
    // their place that share of the mean
    word2: u32,
};

// One run of faces: its patch's slot, its first face, how many it is, and
// what its patch is drawn as (`RUN_STANDIN`; sixteen bytes, so a class's
// runs start on 256 bytes, `far.rs`'s `RUN_ALIGN`).
struct Run {
    slot: u32,
    first: u32,
    count: u32,
    flags: u32,
};

const QUADS: i32 = 32;

// How far above where it stands a face of water is drawn, in blocks
// (`far.rs`'s `WATER_SURFACE`): the top of its highest block of water, less
// the drop `water.wgsl` draws the voxels' surface with -- 14/16.
const WATER_SURFACE: f32 = 0.875;

// `Run::flags`: the run is of a stand-in for voxel nodes not drawn yet
// (`far.rs`'s `FarRole::StandIn` and `RUN_STANDIN`).
const RUN_STANDIN: u32 = 1u;
// How much further along its line of sight a stand-in's corner is drawn,
// as a factor on its distance (`far.rs`'s `STANDIN_BEHIND`).
const STANDIN_BEHIND: f32 = 1.000244140625;

// `far.rs`'s `FarDir`, in its order.
const DIR_TOP: u32 = 0u;
const DIR_POS_X: u32 = 1u;
const DIR_NEG_X: u32 = 2u;
const DIR_POS_Z: u32 = 3u;
// A face's kind (`FarFace::pack`).
const KIND_WATER: u32 = 1u;
const KIND_ROCK: u32 = 2u;
const KIND_WOOD: u32 = 13u;
// Which of a block's faces each direction is, in `face.wgsl`'s order.
const BLOCK_FACE = array<u32, 5>(2u, 0u, 1u, 4u, 5u);

struct VertexOut {
    @builtin(position) clip_pos: vec4<f32>,
    // The lit, fogged colour. The light is the face's, the same at all four
    // corners; the fog is worked out per vertex and interpolated.
    @location(0) color: vec3<f32>,
};

@vertex
fn vs_main(
    @builtin(vertex_index) vertex: u32,
    @builtin(instance_index) instance: u32,
) -> VertexOut {
    let run = runs[instance];
    let nth = vertex / 4u;
    if nth >= run.count {
        // Padding up to the class's size: every corner the same point, so
        // the face has no area and nothing is rasterised.
        var none: VertexOut;
        none.clip_pos = vec4<f32>(0.0, 0.0, 0.0, 1.0);
        none.color = vec3<f32>(0.0);
        return none;
    }
    let face = faces[run.first + nth];
    let word0 = face.word0;
    let word1 = face.word1;
    let word2 = face.word2;
    let dir = (word0 >> 24u) & 0x7u;
    let border = ((word0 >> 27u) & 1u) != 0u;
    // A face of water (issue #342): the top of a quad of water, or a side
    // of one. It stands at its water top, is drawn `WATER_SURFACE` above
    // that, and shows the water's colour.
    // What the face is made of (`FarFace::pack`): 0 ground whose stone is
    // plain stone, 1 water, 2 to 12 ground whose stone is the rock of
    // colour `kind - 2`, 13 a wood's.
    let kind = word0 >> 28u;
    let water = kind == KIND_WATER;
    let wall = dir != DIR_TOP;
    // Which of the face's four corners (`FarFace::shader_corner` is these
    // lines, and a test holds it against `FarFace::corners`): bit 0 of the
    // corner is the high end of the face's ground axis, bit 1 the high end
    // of the other -- up, for a wall. The two wall directions that would
    // otherwise wind clockwise run backwards.
    let k = vertex % 4u;
    let flip = u32(dir == DIR_NEG_X || dir == DIR_POS_Z);
    let e = (k & 1u) ^ flip;
    let u = k >> 1u;
    let corner = e | (u << 1u);
    let i0 = word0 & 0x3Fu;
    let j0 = (word0 >> 6u) & 0x3Fu;
    let di = ((word0 >> 12u) & 0x3Fu) - i0;
    let dj = ((word0 >> 18u) & 0x3Fu) - j0;
    var i = i32(i0 + e * di);
    var j = i32(j0 + select(u, e, wall) * dj);
    let tile = patches[run.slot];
    // The heights are absolute world heights; every other position here is
    // relative to the render anchor, so the anchor's y comes off here -- the
    // eye, the hole and the voxels are all measured from it (issue #379,
    // review finding B1).
    let top = f32(i32(word1 & 0x3FFFu) - 8192) - frame.anchor.y;
    let rise = f32((word1 >> 14u) & 0x1FFFu);
    // Which ground it wears (`FarFace::surface`).
    let wears = word1 >> 27u;
    // A wall's lower corners hang the step below its top, and on the patch's
    // edge a skirt below that. Water's surface, and the upper edge of its
    // sides, lie over where it stands (`FarVertex::y`).
    var y = top + select(0.0, WATER_SURFACE, water);
    if wall && (corner & 2u) == 0u {
        y = top - rise - select(0.0, tile.skirt, border);
    }
    var world = vec3<f32>(
        tile.origin.x + f32(i) * tile.quad,
        y,
        tile.origin.y + f32(j) * tile.quad,
    );
    // Inside the voxels' box, the ground is theirs, and nothing of this is
    // seen there. The box's sides fall on chunk edges, no face crosses one of
    // those lines and a top that touches one is a single quad deep
    // (`cubara_world::far::JOIN_GRID`). No fragment is ever discarded (on a
    // tile-based GPU a discard turns off hidden-surface removal for the whole
    // pipeline); it is all done by moving vertices.
    let faces_x = dir == DIR_POS_X || dir == DIR_NEG_X;
    var seal = CRACK_SEAL;
    // A stand-in's faces are already cut to the ground the voxel nodes it
    // stands in for will draw, inside the box (`far.rs`'s `FarRole`):
    // nothing of the join below is theirs.
    let standin = (run.flags & RUN_STANDIN) != 0u;
    if standin {
        // Drawn where it stands.
    } else if wall {
        // A wall is in the box or out of it as a whole (`far::wall_in_hole`):
        // by a point half a quad along it from this corner, which is the same
        // side of every line for all four corners, and by its top. In the box
        // it is cut off at the box's floor: nothing of it is left above, and
        // what the ground shows under the floor is still drawn.
        let inward = select(0.5, -0.5, (corner & 1u) != 0u) * tile.quad;
        let middle = world.xz + select(vec2<f32>(inward, 0.0), vec2<f32>(0.0, inward), faces_x);
        if all(middle > params.hole_min.xz) && all(middle < params.hole_max.xz)
            && top > params.hole_min.y && top < params.hole_max.y {
            // The step between the corner quad and the next quad along the
            // z side, where the corner quad is the higher (`far::corner_wall`):
            // a wall facing along x, one quad in from the nearest x side,
            // facing away from it, with an end on a z side.
            let lo_x = (world.x - params.hole_min.x) / tile.quad;
            let hi_x = (params.hole_max.x - world.x) / tile.quad;
            let step_x = i32(round(select(-lo_x, hi_x, hi_x < lo_x)));
            let away = (dir == DIR_POS_X && step_x == -1) || (dir == DIR_NEG_X && step_x == 1);
            let run = f32(dj) * tile.quad;
            let run_lo = select(world.z, world.z - run, e == 1u);
            let on_lo = run_lo == params.hole_min.z;
            let on_hi = run_lo + run == params.hole_max.z;
            let corner_wall = faces_x && away && (on_lo || on_hi);
            if corner_wall {
                // Folded onto the z side over the corner quad's part of it:
                // its far end to the box's corner, at its own height.
                let side_z = select(params.hole_max.z, params.hole_min.z, on_lo);
                if world.z != side_z {
                    world.x = world.x + f32(step_x) * tile.quad;
                    world.z = side_z;
                }
            } else {
                world.y = min(world.y, params.hole_min.y);
                // What is left of it, if anything, is under the box. A wall
                // cut down to nothing must stay nothing: sealed, its corners
                // would move apart again, and thousands of walls each a tenth
                // of a pixel tall lie on the box's floor, in sight of an eye
                // underground (seen as three pixels in `golden.rs`'s curtain
                // test).
                seal = 0.0;
            }
        }
    } else if all(world.xz >= params.hole_min.xz) && all(world.xz <= params.hole_max.xz) {
        // A top's corner in the box or on its sides (`far::join` and
        // `far::corner` are these rules, and their tests say why); every
        // other corner is drawn where it stands, without a step of this.
        // How many quads to the nearest side of the box along each axis, as
        // a step in the grid: negative towards the low side.
        let lo = (world.xz - params.hole_min.xz) / tile.quad;
        let hi = (params.hole_max.xz - world.xz) / tile.quad;
        let step = vec2<i32>(round(select(-lo, hi, hi < lo)));
        // From this corner into its face, and whether that face is in the
        // box: the middle of its quad beside this corner, at a height the
        // box holds.
        let into = vec2<i32>(select(1, -1, e == 1u), select(1, -1, u == 1u));
        let middle = world.xz + 0.5 * tile.quad * vec2<f32>(into);
        let face_in = all(middle > params.hole_min.xz) && all(middle < params.hole_max.xz)
            && y > params.hole_min.y && y < params.hole_max.y;
        if face_in && abs(step.x) == 1 && abs(step.y) <= 1 {
            // At a corner of the box (`far::corner`): the first ring folds
            // onto the x side, and the quad after the corner along the z
            // side stretches its skirt over the corner quad's part of it --
            // to the corner, and a skirt deep but on the side itself.
            let toward_x = into.x == step.x;
            i = i + step.x;
            j = select(j, j + step.y, step.y != 0 && !toward_x);
            let drop = step.y != 0 || toward_x;
            world = vec3<f32>(
                tile.origin.x + f32(i) * tile.quad,
                select(y, y - tile.skirt, drop),
                tile.origin.y + f32(j) * tile.quad,
            );
        } else if all(world > params.hole_min.xyz) && all(world < params.hole_max.xyz) {
            // A corner strictly inside the box (`far::join`).
            let ti = i + step.x;
            let tj = j + step.y;
            // The first ring inside becomes a skirt: it drops straight down from
            // the corner on the box's side next to it, as far as the patch's own
            // skirt does. That closes the seam to the voxels, as the wall on the
            // edge of a patch that ends on the box's side already does.
            let snap_x = abs(step.x) == 1 && ti >= 0 && ti <= QUADS;
            let snap_z = abs(step.y) == 1 && tj >= 0 && tj <= QUADS;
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
    }
    // Seal the T-junctions a greedy mesh leaves, as `mesh.wgsl` does and by
    // the same amount (`face.wgsl`'s `CRACK_SEAL`): each corner moves out of
    // its face along the face's two in-plane axes. `corner` bit 0: the high
    // end of the face's ground axis (x for a top and a wall facing along z,
    // z for a wall facing along x); bit 1: the high end of the other (z for
    // a top, up for a wall).
    let su = select(-1.0, 1.0, (corner & 1u) != 0u);
    let sv = select(-1.0, 1.0, (corner & 2u) != 0u);
    var outward = vec3<f32>(su, 0.0, sv);
    if wall {
        outward = select(vec3<f32>(su, sv, 0.0), vec3<f32>(0.0, sv, su), faces_x);
        if water {
            // Not up or down: a wall of water's upper edge is the surface,
            // and sealed upward it stands over the sheet (`FarVertex::outward`).
            outward.y = 0.0;
        }
    }
    let sealed = world + outward * (seal * distance(world, frame.eye.xyz));
    // A stand-in a hair further along the corner's line of sight: the same
    // pixels, a little deeper, so a voxel node of the same ground drawn
    // already keeps them all.
    let behind = frame.eye.xyz + (sealed - frame.eye.xyz) * STANDIN_BEHIND;

    var out: VertexOut;
    out.clip_pos = frame.view_proj * vec4<f32>(select(sealed, behind, standin), 1.0);
    // A top shows the trees on it no longer drawn one by one.
    var tint = vec4<f32>(0.0);
    if !wall {
        let wooded = f32(word2 >> 24u) / 255.0 * params.ground_top[wears].w;
        tint = tree_tint(sealed, wooded, tile.quad);
    }
    // Water is its own colour, open to the sky (`far.rs`'s `face_colour`):
    // with the light and the haze below, what `water.wgsl` gives the voxels'
    // water where its alpha has reached 1, at the join.
    // (A wood's has the whole byte, for which of its colours it is.)
    let bits = select(31u, 255u, kind == KIND_WOOD);
    let mean = f32(select(word1 >> 14u, word2 >> 24u, wall) & bits) / 31.0;
    let colour = select(face_colour(dir, wears, word2, kind, mean) * face_open(word2), params.water_color.rgb, water);
    // A side of water is lit as its surface is: from here it is a river's step from one
    // block down to the next, and lit as a wall it drew a dark line across the water.
    let looks = BLOCK_FACE[select(dir, DIR_TOP, water)];
    out.color = shade(sealed, colour, select(block_light(looks), water_light(looks), water), tint);
    return out;
}

// **What a top shows of its trees that are not drawn one by one** (issue
// #433 item 1): `.a` the share of the top's ground they hide from the eye,
// `.rgb` the lit colour they show there -- for a top at `p` whose share of
// ground a tree may grow on is `wooded`.
//
// A far tree shrinks to nothing as its size on screen falls through the
// fade (`fade.wgsl`, `far_trees.wgsl`); what it no longer covers, `1 - s^2`
// of its area, the top shows instead. A stand-in seen along `v` (towards
// the eye) hides its top's area of the ground under it, and its sides'
// area facing the eye over `v.y` -- the ground behind it, a shadow as long
// as the tree is tall over the slope of the line of sight. But only the
// trees standing on a top can hide it, and a top is `quad` deep: a point
// of it is hidden by the trees in front of it on the top, as far as a
// shadow reaches, which over the top's depth is a share `1 - L / 2 quad`
// of the shadows (`L` their length), or `quad / 2 L` of them when they are
// longer than the top. Trees standing at random, `n` a square block, leave
// `exp(-n * hidden)` of the top in sight. Summed over the trunk heights,
// each fading by its own height. Seen straight down it is the share the
// canopies cover from above; seen low over a wide top, more, as a wood is.
// Zero where every tree is drawn whole, and for a top without trees.
//
// Of a stand-in's faces the eye sees its top and, along each horizontal
// axis, the side towards it: three directions, whose areas and colours are
// `params.tree_colour[k]`'s slots (+X 0, -X 1, +Y 2, +Z 3, -Z 4,
// `far_trees.rs`'s `TINT_DIRECTIONS`). No local array, and nothing written
// through a varying index: DX12's compiler cannot address one.
fn tree_tint(p: vec3<f32>, wooded: f32, quad: f32) -> vec4<f32> {
    let heights = u32(params.tree_fade.x);
    if heights == 0u || wooded <= 0.0 {
        return vec4<f32>(0.0);
    }
    let to_eye = frame.eye.xyz - p;
    let dist = length(to_eye);
    // Nearer than this every trunk height is drawn whole (`TintGpu`'s
    // `view.y`): nothing to tint -- all the far terrain the trees cover.
    if dist <= params.tree_view.y {
        return vec4<f32>(0.0);
    }
    // The line of sight, or straight up for the share the canopies cover
    // seen from above (a measurement's, `TintView::FromAbove`).
    let v = select(to_eye / max(dist, 1e-3), vec3<f32>(0.0, 1.0, 0.0), params.tree_view.x > 0.5);
    // A top seen from under it, or edge on, shows nothing of what stands on it.
    if v.y <= 1e-4 {
        return vec4<f32>(0.0);
    }
    let east = v.x > 0.0;
    let south = v.z > 0.0;
    let sx = select(1u, 0u, east);
    let sz = select(4u, 3u, south);
    // How each seen face is lit (`trees.wgsl`'s light).
    let lit_top = block_light(BLOCK_FACE[DIR_TOP]);
    let lit_x = block_light(select(1u, 0u, east));
    let lit_z = block_light(select(5u, 4u, south));
    // How much of a face each way the line of sight sees, per block of
    // ground, over `v.y`: the top's is 1, a side's its projected area (not
    // a light; that is `block_light`'s, above) times its shadow's share
    // on the top, below. And how far behind it a tree's side hides the
    // ground, per block of its height: the line of sight's run over its rise.
    let fx = abs(v.x) / v.y;
    let fz = abs(v.z) / v.y;
    let run = length(v.xz) / v.y;
    var hidden = 0.0;
    var colour = vec3<f32>(0.0);
    for (var k = 0u; k < heights; k++) {
        let h = params.tree_height[k];
        let s = tree_scale(h.y, dist, params.tree_fade);
        let missing = 1.0 - s * s;
        if missing <= 0.0 {
            continue;
        }
        // The share of the sides' shadows that falls on the top, `quad`
        // deep, its trees standing anywhere on it.
        let shadow = h.y * run;
        let on_top = select(quad / (2.0 * shadow), 1.0 - shadow / (2.0 * quad), shadow < quad);
        let wx = fx * on_top;
        let wz = fz * on_top;
        let ct = params.tree_colour[k][2u];
        let cx = params.tree_colour[k][sx];
        let cz = params.tree_colour[k][sz];
        // `mix(ao_floor, 1, open)` is linear in `open`: over the faces of a
        // direction, `ao_floor * sum(area * colour) + (1 - ao_floor) *
        // sum(area * colour * open)`.
        let area = ct.w + wx * cx.w + wz * cz.w;
        let seen = lit_top * mix(params.tree_open[k][2u].rgb, ct.rgb, frame.ambient.z)
            + wx * lit_x * mix(params.tree_open[k][sx].rgb, cx.rgb, frame.ambient.z)
            + wz * lit_z * mix(params.tree_open[k][sz].rgb, cz.rgb, frame.ambient.z);
        let n = h.x * wooded * missing;
        hidden += n * area;
        colour += n * seen;
    }
    if hidden <= 0.0 {
        return vec4<f32>(0.0);
    }
    return vec4<f32>(colour / hidden, 1.0 - exp(-hidden));
}

// ---------------------------------------------------------------------------
// What a face shows. `far.rs`'s `face_colour` and `face_open` are the CPU's
// form of these two.
// ---------------------------------------------------------------------------

// **The one place a face's colour is decided** (the seam issue #422 asks
// for): the mix of the surface block, soil and stone its third word carries
// -- the surface block's side on a wall, its top on a top. A wall's mix is
// what level 0's risers facing its way are made of (issue #423 decision 2);
// a top's is the surface block, or the floor of a pit level 0 shows from
// above there (`WorldGen::top_layer`).
fn face_colour(dir: u32, wears: u32, word2: u32, kind: u32, mean: f32) -> vec3<f32> {
    let surface = f32(word2 & 0xFFu) / 255.0;
    let soil = f32((word2 >> 8u) & 0xFFu) / 255.0;
    // The colours of the ground the face wears (`FarFace::surface`).
    let side = params.ground_side[wears].rgb;
    let shown = select(side, params.ground_top[wears].rgb, dir == DIR_TOP);
    // The stone under it: plain, or the rock of its layer in that rock's
    // colour (`FarFace::rock`) with its share of the `mean` of all rock.
    var stone = params.stone_color.rgb;
    if kind == KIND_WOOD {
        // A wood's: which of its colours (`far.rs`'s `WOODS`) stands where the share of
        // the mean does.
        stone = params.rock_color[min(KIND_WOOD - KIND_ROCK + u32(mean * 31.0 + 0.5), 72u)].rgb;
    } else if kind >= KIND_ROCK {
        stone = mix(params.rock_color[min(kind - KIND_ROCK, 10u)].rgb, params.rock_mean.rgb, mean);
    }
    return shown * surface + params.ground_soil[wears].rgb * soil + stone * (1.0 - surface - soil);
}

// How much of its light a face keeps: `mesh.wgsl`'s ambient occlusion,
// `mix(ao_floor, 1, open)`, for a face as open as level 0's are on average
// over the same ground.
fn face_open(word2: u32) -> f32 {
    let open = f32((word2 >> 16u) & 0xFFu) / 255.0;
    return mix(frame.ambient.z, 1.0, open);
}

// A face of colour `colour` in the light `light` (`face.wgsl`'s, as `mesh.wgsl`
// lights a block's face) at `p`, without texture or ambient occlusion; then
// `tint` over it
// (`tree_tint`: the trees on a top not drawn one by one, lit colour and
// share); then the fog.
fn shade(p: vec3<f32>, colour: vec3<f32>, light: vec3<f32>, tint: vec4<f32>) -> vec3<f32> {
    let lit = mix(colour * light, tint.rgb, tint.a);

    let dist = distance(p, frame.eye.xyz);
    let edge = select(0.0, smoothstep(frame.fog.x, frame.fog.y, dist), frame.fog.y > frame.fog.x);
    let fog_amount = max(edge, haze_amount(frame.eye.xyz, p, frame.haze, frame.anchor.y));
    return mix(lit, haze_colour(frame.eye.xyz, p), fog_amount);
}

@fragment
fn fs_main(in: VertexOut) -> @location(0) vec4<f32> {
    return vec4<f32>(in.color, 1.0);
}
