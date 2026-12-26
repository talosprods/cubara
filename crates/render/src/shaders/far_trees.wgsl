// Trees on the far terrain (issue #433 item 1, `far_trees.rs`): one
// instance a tree, drawn as its stand-in -- a few axis-aligned boxes in the
// flat colours the level-3 silhouette has per face direction -- of which
// each box draws the face of each axis that faces the eye. There is no
// vertex buffer of the model's own: a vertex index is a face slot (a box and
// an axis it has faces along, `far_trees.rs`'s `StandIn::slots`) and one of
// its four corners.
//
// Lit as `trees.wgsl` lights a silhouette face (the same sun, ambient and
// `mix(ao_floor, 1, open)`) and fogged as it is, per vertex: a far tree is a
// few pixels, and its faces are flat. It shrinks about the foot of its
// trunk as its size on screen falls from the pixels it is drawn whole at to
// those it is gone at (`fade.wgsl`); the far terrain's tops take over what
// it no longer covers (`far.wgsl`'s `tree_tint`).

const MAX_BOXES: u32 = 3u;
const PIVOT: vec3<f32> = vec3<f32>(0.5, 0.0, 0.5);
const ALONG: vec3<u32> = vec3<u32>(0u, 1u, 2u);

// One box of a stand-in, in blocks from the trunk's base block, and per face
// (+X -X +Y -Y +Z -Z) its colour and openness; `.w` below zero: a face it
// does not draw.
struct Box {
    min: vec4<f32>,
    max: vec4<f32>,
    faces: array<vec4<f32>, 6>,
};

// `far_trees.rs`'s `ParamsGpu`.
struct Params {
    // .x the face slots a tree draws, .y/.z/.w the fade (`fade.wgsl`).
    fade: vec4<f32>,
    // Per face slot, `.x` the box, `.y` the axis.
    slots: array<vec4<u32>, 9>,
    // Per stand-in (`far_trees.rs`'s `MAX_FORMS`), `.x` its height in blocks,
    // `.y` the radius of a sphere about its middle holding every box of it,
    // `.z` the height it fades by.
    tall: array<vec4<f32>, 32>,
    // Per stand-in, `MAX_BOXES` boxes.
    boxes: array<Box, 96>,
};

@group(1) @binding(0) var<uniform> params: Params;

struct VsIn {
    @builtin(vertex_index) vertex: u32,
    // Per instance (`far_trees.rs`'s `FarTreeInstance`): the trunk's foot --
    // the middle of its base block's floor -- relative to the anchor, and
    // which stand-in it is drawn as.
    @location(0) foot: vec3<f32>,
    @location(1) height: u32,
};

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) color: vec3<f32>,
};

// How a face of a tree looks at `p`: `face` its colour and openness, `d` which
// way it looks (`Face` order).
fn face_at(face: vec4<f32>, d: u32, p: vec3<f32>) -> vec3<f32> {
    let lit = face.rgb * block_light(d) * mix(frame.ambient.z, 1.0, face.w);
    let dist = distance(p, frame.eye.xyz);
    let edge = select(0.0, smoothstep(frame.fog.x, frame.fog.y, dist), frame.fog.y > frame.fog.x);
    let fog_amount = max(edge, haze_amount(frame.eye.xyz, p, frame.haze, frame.anchor.y));
    return mix(lit, haze_colour(frame.eye.xyz, p), fog_amount);
}

@vertex
fn vs_main(in: VsIn) -> VsOut {
    // Every corner of a face not drawn is the same point: no area, nothing
    // rasterised (`far.wgsl` pads its runs the same way).
    var out: VsOut;
    out.clip_pos = vec4<f32>(0.0, 0.0, 0.0, 1.0);
    out.color = vec3<f32>(0.0);
    let slot = in.vertex / 4u;
    let corner = in.vertex % 4u;
    if slot >= u32(params.fade.x) {
        return out;
    }
    let b = params.slots[slot].x;
    let axis = params.slots[slot].y;
    let height = in.height;
    let tall = params.tall[height].x;
    let middle = in.foot + vec3<f32>(0.0, 0.5 * tall, 0.0);
    let s = tree_scale(params.tall[height].z, distance(middle, frame.eye.xyz), params.fade);
    if s <= 0.0 {
        return out;
    }
    // A tree off screen costs this and no more: the sphere about its middle
    // that holds it (`.y`) is behind the eye, or past a side plane of the
    // frustum. A side plane is the clip-space row `w +- x` (or `y`), whose
    // normal is at most `1 + |row x|` long, so a centre further outside than
    // the radius times that is outside by more than the radius.
    let c = frame.view_proj * vec4<f32>(middle, 1.0);
    let radius = params.tall[height].y;
    let vp = frame.view_proj;
    let kx = radius * (1.0 + length(vec3<f32>(vp[0].x, vp[1].x, vp[2].x)));
    let ky = radius * (1.0 + length(vec3<f32>(vp[0].y, vp[1].y, vp[2].y)));
    if c.w < -radius || abs(c.x) > c.w + kx || abs(c.y) > c.w + ky {
        return out;
    }
    // Read in place, not copied out: `boxes` is a uniform array.
    let bi = height * MAX_BOXES + b;
    // The box, shrunk about the trunk's foot: `PIVOT` in its frame.
    let lo = in.foot + (params.boxes[bi].min.xyz - PIVOT) * s;
    let hi = in.foot + (params.boxes[bi].max.xyz - PIVOT) * s;
    // Of the box's two faces along `axis`, the one on the eye's side of its
    // middle; when the eye is between that face's plane and the middle (a
    // top seen from under it), it winds away from the eye and is culled.
    // `axis` picked out by a mask, as `high` below is.
    let on_axis = select(vec3<f32>(0.0), vec3<f32>(1.0), ALONG == vec3<u32>(axis));
    let positive = dot(frame.eye.xyz, on_axis) > 0.5 * dot(lo + hi, on_axis);
    let d = axis * 2u + select(1u, 0u, positive);
    let face = params.boxes[bi].faces[d];
    if face.w < 0.0 {
        return out;
    }
    // The corner: bit 0 the high end of the face's first other axis, bit 1
    // of its second, the first flipped on a positive face so both wind
    // counter-clockwise seen from outside with the indices [0, 2, 1, 1, 2, 3]
    // (`far_trees.rs`'s `tree_indices`).
    let u = (axis + 1u) % 3u;
    let v = (axis + 2u) % 3u;
    let e = (corner & 1u) ^ select(0u, 1u, positive);
    let f = corner >> 1u;
    // Which coordinates are the box's high end, as a mask rather than by
    // writing `p[axis]`: a vector written through a varying index is what
    // DX12's shader compiler cannot do ("not natively addressable").
    let high = ((ALONG == vec3<u32>(axis)) & vec3<bool>(positive))
        | ((ALONG == vec3<u32>(u)) & vec3<bool>(e == 1u))
        | ((ALONG == vec3<u32>(v)) & vec3<bool>(f == 1u));
    let p = select(lo, hi, high);
    out.clip_pos = frame.view_proj * vec4<f32>(p, 1.0);
    out.color = face_at(face, d, p);
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    return vec4<f32>(in.color, 1.0);
}

// **The same tree with each box's corners shared by its faces** (#365,
// `far_trees.rs`'s `corner_indices`): a vertex index is a box (eight a box) and
// one of its corners, bit 0, 1 and 2 set at the end away from the eye along x,
// y and z. A face is drawn in the colour of its first vertex, the one corner
// that no other face that is drawn has; the others need a place alone. That
// colour is the one of the face's middle: at the corner itself the haze of a
// low sun was up to 13 of 255 off on a face that fills a tenth of the view.
//
// A box mirrored so its near corner is by the eye winds either way round, so
// nothing is culled by its winding: a face the eye is behind the plane of (a
// top seen from under it) lies behind the box's faces by the eye.
struct CornerOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) @interpolate(flat) color: vec3<f32>,
};

@vertex
fn vs_corner(in: VsIn) -> CornerOut {
    var out: CornerOut;
    out.clip_pos = vec4<f32>(0.0, 0.0, 0.0, 1.0);
    out.color = vec3<f32>(0.0);
    let height = in.height;
    let middle = in.foot + vec3<f32>(0.0, 0.5 * params.tall[height].x, 0.0);
    let s = tree_scale(params.tall[height].z, distance(middle, frame.eye.xyz), params.fade);
    if s <= 0.0 {
        return out;
    }
    let corner = in.vertex & 7u;
    let bi = height * MAX_BOXES + (in.vertex >> 3u);
    let lo = in.foot + (params.boxes[bi].min.xyz - PIVOT) * s;
    let hi = in.foot + (params.boxes[bi].max.xyz - PIVOT) * s;
    let positive = frame.eye.xyz > 0.5 * (lo + hi);
    let near = select(lo, hi, positive);
    let away = (vec3<u32>(corner) & vec3<u32>(1u, 2u, 4u)) != vec3<u32>(0u);
    var p = select(near, select(hi, lo, positive), away);
    // The corner away from the eye along two axes is the third axis' face's own.
    let own = (vec3<u32>(corner) == vec3<u32>(6u, 5u, 3u));
    if any(own) {
        let axis = select(select(0u, 1u, own.y), 2u, own.z);
        let d = axis * 2u + select(1u, 0u, any(own & positive));
        let face = params.boxes[bi].faces[d];
        if face.w < 0.0 {
            // No such face: both its triangles without area.
            p = near;
        } else {
            out.color = face_at(face, d, select(0.5 * (lo + hi), near, own));
        }
    }
    out.clip_pos = frame.view_proj * vec4<f32>(p, 1.0);
    return out;
}

@fragment
fn fs_corner(in: CornerOut) -> @location(0) vec4<f32> {
    return vec4<f32>(in.color, 1.0);
}
