// Loose drops over water that breaks (`docs/WATER_FLOW.md` 7.7).
//
// A drop has no memory. Where it is follows from its number, the clock of the
// water that runs and the place it is thrown from: a throw under gravity,
// worked out anew for every frame. Nothing is stepped and nothing is uploaded:
// the places are in the water's mesh (`cubara_voxel::stream::Splash`).
//
// An instance is one place, and six vertices of it are a drop. Drops are opaque
// and write depth like a block's faces, before the water is drawn: water in
// front of one covers it, and water behind it does not.

// The water arena's origins, as in `water.wgsl`.
@group(1) @binding(0) var<storage, read> node_origins: array<vec4<f32>>;

// How far off drops grow fewer, and where there is none left, in blocks
// (`drops.rs`).
override drops_near: f32 = 16.0;
override drops_far: f32 = 40.0;
// How high the highest goes, in blocks (`cubara_voxel::WaterLook`).
override drops_high: f32 = 0.8;

// Blocks a second a second. Chosen: half a player's, under which a splash is
// over before one has seen it.
const GRAVITY: f32 = 16.0;
// How long the clock counts (`cubara_voxel::water::CLOCK_SECONDS`).
const CLOCK_SECONDS: f32 = 256.0;
// How many times a drop is thrown while it counts, at least, and how many more
// at most. The most is a throw every 1.25 s, and none lasts longer: 1.21 s over
// the deepest edge (`no_throw_outlasts_its_turn`).
const THROWS: f32 = 144.0;
const MORE_THROWS: f32 = 60.0;
// The way a wall looks, by its number.
const LOOKS = array<vec2<f32>, 4>(
    vec2<f32>(1.0, 0.0),
    vec2<f32>(0.0, 1.0),
    vec2<f32>(-1.0, 0.0),
    vec2<f32>(0.0, -1.0),
);
const FACE_UP: u32 = 2u;
// Over which share of its throw, the last of it, a drop goes to nothing.
const WANES: f32 = 0.35;
// The darkest a drop is, as a share of the foam's blue, which is the lightest:
// from the streaks of the fall beside it to its foam. Chosen, and no white: the
// owner finds the white of the water a little much, and a loose square of it
// over brown soil is seen as snow.
const DARKEST: f32 = 0.5;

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

// `place`: as `drops.rs` packs a place (`Place`).
@vertex
fn vs_main(@builtin(vertex_index) vertex: u32, @location(0) place: vec3<u32>) -> DropOut {
    let units = vec3<f32>(vec3<u32>(place.x, place.x >> 9u, place.x >> 18u) & vec3<u32>(0x1FFu));
    let looks = LOOKS[(place.x >> 27u) & 3u];
    let lip = ((place.x >> 29u) & 1u) == 1u;
    let fall = f32(place.x >> 30u);
    let deep = f32((place.y >> 14u) & 0xFu) * 0.5;
    let foot = node_origins[place.y & 0x3FFFu].xyz + (units - vec3<f32>(0.0, 16.0, 0.0)) / 16.0;
    let own = (place.y >> 18u) * 16u + vertex / 6u;

    // It is thrown over and over, each time another way, as many whole times
    // while the clock counts: so the clock starts again and no drop jumps.
    let times = THROWS + floor(chance(own, 1u) * MORE_THROWS);
    let count = frame.water.z * times / CLOCK_SECONDS + chance(own, 2u);
    let throw_ = own + (u32(count) % u32(times)) * 0x2545F491u;
    let since = fract(count) * CLOCK_SECONDS / times;

    // The higher the fall, the higher from its foot; over a lip only a little,
    // and further out.
    let share = select(0.4 + 0.2 * fall, 0.25, lip);
    let high = drops_high * share * mix(0.2, 1.0, chance(throw_, 3u));
    let up = sqrt(2.0 * GRAVITY * high);
    let aside = vec2<f32>(-looks.y, looks.x);
    let out_by = mix(0.3, 1.0, chance(throw_, 4u)) * select(1.2, 1.5, lip);
    let over = looks * out_by + aside * (chance(throw_, 5u) - 0.5);
    let along = looks / 16.0 + aside * (chance(throw_, 6u) - 0.5);
    let at = foot + vec3<f32>(along.x, 0.0, along.y)
        + vec3<f32>(over.x, up - 0.5 * GRAVITY * since, over.y) * since;
    // When it is in the water again: a little under it, for a sheet slants.
    let below = select(0.125, max(deep, 0.125), lip);
    let life = (up + sqrt(up * up + 2.0 * GRAVITY * below)) / GRAVITY;

    // Fewer the further off, each gone at a distance of its own.
    let off = distance(foot, frame.eye.xyz);
    let some = clamp((drops_far - off) / (drops_far - drops_near), 0.0, 1.0);
    let shows = since < life && chance(own, 7u) < some;

    // A square that faces the eye, about a texel of a block wide. It goes to
    // nothing at the end of its throw, and one that falls further than is known
    // on all of its way.
    let lost = lip && deep > 7.0;
    let wide = select(0.75, 1.5, chance(throw_, 8u) > 0.75) / 16.0
        * min((1.0 - since / life) * select(1.0 / WANES, 1.0, lost), 1.0);
    let to_eye = normalize(frame.eye.xyz - at);
    let right = normalize(cross(vec3<f32>(0.001, 1.0, 0.0), to_eye));
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(-0.5, -0.5), vec2<f32>(0.5, -0.5), vec2<f32>(0.5, 0.5),
        vec2<f32>(-0.5, -0.5), vec2<f32>(0.5, 0.5), vec2<f32>(-0.5, 0.5),
    );
    let corner = corners[vertex % 6u] * wide;
    let world_pos = at + right * corner.x + cross(to_eye, right) * corner.y;

    var out: DropOut;
    // What does not show is six vertices in one place outside the view.
    out.clip_pos = vec4<f32>(2.0, 2.0, 2.0, 1.0);
    if shows {
        out.clip_pos = frame.view_proj * vec4<f32>(world_pos, 1.0);
    }
    // Lit and hazed as the water it jumps from: its top, by as much daylight
    // as reaches there.
    let sky = sky_curve(f32(place.z));
    let light = seen_light(sky, water_light(FACE_UP));
    let lit = FOAM_COLOUR * mix(DARKEST, 1.0, chance(own, 9u)) * light;
    let haze = sky * haze_amount(frame.eye.xyz, world_pos, frame.haze, frame.anchor.y);
    out.color = mix(lit, haze_colour(frame.eye.xyz, world_pos), haze);
    return out;
}

@fragment
fn fs_main(in: DropOut) -> @location(0) vec4<f32> {
    return vec4<f32>(in.color, 1.0);
}
