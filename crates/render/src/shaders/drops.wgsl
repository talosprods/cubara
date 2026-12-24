// Loose drops over water that breaks (`docs/WATER_FLOW.md` 7.7).
//
// A drop has no memory. Where it is follows from its number, the clock of the
// water that runs and the spring it is thrown from: a throw under gravity,
// worked out anew for every frame. Nothing is stepped, and nothing is uploaded
// but the springs, and those only when the eye has moved on (`drops.rs`).
//
// One draw with no vertex buffer: six vertices a drop, told apart by their
// number alone. Drops are opaque and write depth like a block's faces, before
// the water is drawn: water before one covers it, and water behind it does not.

struct Spring {
    // Where its drops start, in blocks from the render anchor, and what tells
    // them from any other spring's.
    at: vec3<f32>,
    seed: u32,
    // How far over the ground they fly in a second, how fast they go up, and
    // how far below their start is what they fall into.
    out: vec2<f32>,
    up: f32,
    below: f32,
};
@group(1) @binding(0) var<storage, read> springs: array<Spring>;

// How many drops a spring has (`drops.rs`), and how many of them there are to
// see (`cubara_voxel::WaterLook::drops`), 0 to 1.
override drops_a_spring: u32 = 8u;
override drops_share: f32 = 1.0;
// How far off drops grow fewer, and where there is none left, in blocks.
override drops_near: f32 = 16.0;
override drops_far: f32 = 48.0;

// Blocks a second a second. Chosen: half a player's, under which a splash is
// over before one has seen it.
const GRAVITY: f32 = 16.0;
// How long the clock counts (`cubara_voxel::water::CLOCK_SECONDS`).
const CLOCK_SECONDS: f32 = 256.0;

// 0 to 1 by the number `n`, another for every `salt`.
fn chance(n: u32, salt: u32) -> f32 {
    let x = (n ^ (salt * 0x9E3779B9u)) * 747796405u + 2891336453u;
    let y = ((x >> ((x >> 28u) + 4u)) ^ x) * 277803737u;
    return f32(((y >> 22u) ^ y) >> 8u) / 16777216.0;
}

struct DropOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) @interpolate(flat) color: vec3<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vertex: u32) -> DropOut {
    let drop = vertex / 6u;
    let spring = springs[drop / drops_a_spring];
    let own = spring.seed + drop % drops_a_spring;

    // It is thrown over and over, each time another way, as many whole times
    // while the clock counts: so the clock starts again and no drop jumps.
    let times = 320.0 + floor(chance(own, 1u) * 128.0);
    let count = frame.water.z * times / CLOCK_SECONDS + chance(own, 2u);
    let throw_ = own + (u32(count) % u32(times)) * 0x2545F491u;
    let since = fract(count) * CLOCK_SECONDS / times;

    let up = spring.up * mix(0.4, 1.0, chance(throw_, 3u));
    let aside = vec2<f32>(-spring.out.y, spring.out.x);
    let out = spring.out * mix(0.3, 1.0, chance(throw_, 4u)) + aside * (chance(throw_, 5u) - 0.5);
    let along = normalize(aside) * (chance(throw_, 6u) - 0.5);
    let place = spring.at
        + vec3<f32>(along.x, 0.0, along.y)
        + vec3<f32>(out.x, up - 0.5 * GRAVITY * since, out.y) * since;
    // When it is back in the water.
    let life = (up + sqrt(up * up + 2.0 * GRAVITY * spring.below)) / GRAVITY;

    // Fewer the further off, each gone at a distance of its own.
    let off = distance(spring.at, frame.eye.xyz);
    let some = drops_share * clamp((drops_far - off) / (drops_far - drops_near), 0.0, 1.0);
    let shows = since < life && chance(own, 7u) < some;

    // A square that faces the eye, one texel of a block wide or two.
    let to_eye = normalize(frame.eye.xyz - place);
    let right = normalize(cross(vec3<f32>(0.001, 1.0, 0.0), to_eye));
    let high = cross(to_eye, right);
    let wide = select(1.0, 2.0, chance(throw_, 8u) > 0.75) / 16.0;
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(-0.5, -0.5), vec2<f32>(0.5, -0.5), vec2<f32>(0.5, 0.5),
        vec2<f32>(-0.5, -0.5), vec2<f32>(0.5, 0.5), vec2<f32>(-0.5, 0.5),
    );
    let corner = corners[vertex % 6u] * wide;
    let world_pos = place + right * corner.x + high * corner.y;

    var out_: DropOut;
    // What does not show is six vertices in one place outside the view.
    out_.clip_pos = vec4<f32>(2.0, 2.0, 2.0, 1.0);
    if shows {
        out_.clip_pos = frame.view_proj * vec4<f32>(world_pos, 1.0);
    }
    // Lit like the water's surface, and as dark as it at night.
    let lit = mix(FOAM_COLOUR, WHITE, chance(own, 9u))
        * face_light(vec3<f32>(0.0, 1.0, 0.0)) * frame.zenith.w;
    let haze = haze_amount(frame.eye.xyz, world_pos, frame.haze, frame.anchor.y);
    out_.color = mix(lit, haze_colour(frame.eye.xyz, world_pos), haze);
    return out_;
}

@fragment
fn fs_main(in: DropOut) -> @location(0) vec4<f32> {
    return vec4<f32>(in.color, 1.0);
}
