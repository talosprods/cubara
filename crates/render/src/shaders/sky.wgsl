// What stands in the sky (`sky_pass.rs`): the sun, the moon and the stars as
// square quads at the far plane, the air's colours behind them and the clouds
// before them. Drawn after everything opaque, where the depth is still the far
// plane's, so land covers it and no covered pixel is shaded.
//
// The air and the clouds are the same for every pixel that looks one way, and
// change slowly: `cs_sky` works them out over the whole dome, a strip of a map
// at a time, and a pixel of sky reads that map once. The stars are worked out as
// seldom (`cs_stars`), and turn in between.

struct SkyThings {
    // .xyz toward it, .w half its side, as the tangent of the angle.
    sun: vec4<f32>,
    moon: vec4<f32>,
    // .w how bright the light round it is (`halo`).
    sun_color: vec4<f32>,
    // The stars' turn about the path's axis, as three columns; [0].w how
    // bright they are, 0 by day.
    turn: array<vec4<f32>, 3>,
    // The clouds' colours (`clouds.rs`): of the light on the heaps and on the
    // veils, each round what lights them in [0] and far from it in [1], and of
    // the heaps' shade; heap_light[0].w is how far the second map has taken
    // over from the first.
    heap_light: array<vec4<f32>, 2>,
    veil: array<vec4<f32>, 2>,
    heap_shade: vec4<f32>,
    // How strongly the heaps and the veils shine: .x on every side, .y close
    // round what lights them, .z wide round it.
    heaps_shine: vec4<f32>,
    veils_shine: vec4<f32>,
    // How far the wind has carried them since the first map's moment (.xy) and
    // since the second's (.zw), in heights of their base.
    way: vec4<f32>,
    // Toward the sun or the moon, whichever lights them.
    lit_by: vec4<f32>,
    // .x how far under the horizon the sky is drawn, as a slope, .y the first
    // row of the map to draw, .zw how far the wind has carried the clouds since
    // the moment of the one that shows.
    drawn: vec4<f32>,
};

@group(1) @binding(0) var<uniform> sky: SkyThings;
// Two maps of the clouds (`cloud_map.wgsl`), the one going over into the other.
@group(1) @binding(1) var clouds_from: texture_2d<f32>;
@group(1) @binding(2) var clouds_to: texture_2d<f32>;
@group(1) @binding(3) var clouds_sampler: sampler;
// The finished sky over the dome, and the next one, while it is drawn.
@group(1) @binding(4) var whole: texture_2d<f32>;
@group(2) @binding(0) var next_whole: texture_storage_2d<rgba8unorm, write>;

struct Star {
    // .xyz where it stands, in the frame that turns: its z is the axis. .w half
    // its side over how far it is from that axis.
    at: vec4<f32>,
    // .a how much of it is seen.
    color: vec4<f32>,
};
@group(2) @binding(1) var<storage, read_write> stars: array<Star>;

// Whether there are any. Without them nothing here reads a map.
override CLOUDS: bool = false;

// The clouds in a direction: two samples. What was there when a map was drawn
// has been carried on since.
fn clouds_in(dir: vec3<f32>) -> vec4<f32> {
    if dir.y <= 0.0 {
        return vec4(0.0);
    }
    let from_there = dome_place(dir + vec3(sky.way.x, 0.0, sky.way.y) * dir.y);
    let to_there = dome_place(dir + vec3(sky.way.z, 0.0, sky.way.w) * dir.y);
    return mix(
        textureSampleLevel(clouds_from, clouds_sampler, from_there, 0.0),
        textureSampleLevel(clouds_to, clouds_sampler, to_there, 0.0),
        sky.heap_light[0].w,
    );
}

// How much of its light a cloud sends on nearly the way it came: 1 aside, much
// more before the light itself (Henyey and Greenstein).
fn sent_on(toward: f32, g: f32) -> f32 {
    let d = 1.0 + g * g - 2.0 * g * toward;
    return (1.0 - g * g) / (d * sqrt(d));
}

// A bright colour made to fit the screen with its hue whole: past three
// quarters it grows ever slower and never reaches white. Cut off at 1 a cloud
// before the sun is a white patch without a shape.
fn gentle(colour: vec3<f32>) -> vec3<f32> {
    let most = max(max(colour.r, colour.g), colour.b);
    let past = max(most - 0.75, 0.0) * 4.0;
    return colour * select(1.0, (0.75 + 0.25 * past / (1.0 + past)) / most, past > 0.0);
}

// `behind` with the clouds in front of it, which are `here` (`clouds_in`); `air`
// is the clear sky's colour in that direction, and some of it stands before them
// too.
fn behind_clouds(behind: vec3<f32>, air: vec3<f32>, dir: vec3<f32>, here: vec4<f32>) -> vec3<f32> {
    let toward = dot(dir, sky.lit_by.xyz);
    let near = smoothstep(-0.35, 0.95, toward);
    let shine = vec3(1.0, sent_on(toward, 0.84), sent_on(toward, 0.35));
    let veil = mix(sky.veil[1].rgb, sky.veil[0].rgb, near) * dot(shine, sky.veils_shine.xyz);
    let veiled = mix(behind, gentle(veil), here.b);
    let light = mix(sky.heap_light[1].rgb, sky.heap_light[0].rgb, near)
        * dot(shine, sky.heaps_shine.xyz);
    let shade = mix(sky.heap_shade.rgb, air, 0.25);
    // The map's shares hold the cover; what a heap itself shows is without it.
    let heap = gentle((light * here.r + shade * here.g) / max(here.a, 1e-3));
    return mix(veiled, heap, here.a);
}

struct DiscOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) dir: vec3<f32>,
    // -1..1 over the quad.
    @location(1) uv: vec2<f32>,
    @location(2) @interpolate(flat) moon: u32,
};

const MOON_COLOR: vec3<f32> = vec3<f32>(0.55, 0.60, 0.72);
// The light round it.
const MOONLIGHT: vec3<f32> = vec3<f32>(0.24, 0.42, 0.95);

// The place in clip space of a direction: no translation, and at the far plane
// exactly.
fn far_off(dir: vec3<f32>) -> vec4<f32> {
    let clip = frame.view_proj * vec4(dir, 0.0);
    return vec4(clip.xy, 0.0, clip.w);
}

// A square of four corners.
fn corner(v: u32) -> vec2<f32> {
    return vec2(f32(v & 1u), f32(v >> 1u)) * 2.0 - 1.0;
}

// The sun and the moon.
@vertex
fn vs_disc(@builtin(vertex_index) v: u32, @builtin(instance_index) moon: u32) -> DiscOut {
    let disc = select(sky.sun, sky.moon, moon == 1u);
    // The square stands upright, whichever way it is looked at: neither ever
    // passes overhead.
    let across = cross(disc.xyz, vec3(0.0, 1.0, 0.0));
    let side = select(vec3(1.0, 0.0, 0.0), normalize(across), dot(across, across) > 1e-4);
    var out: DiscOut;
    out.uv = corner(v);
    out.dir = disc.xyz + (side * out.uv.x + cross(side, disc.xyz) * out.uv.y) * disc.w;
    out.pos = far_off(out.dir);
    out.moon = moon;
    return out;
}

@fragment
fn fs_disc(in: DiscOut) -> @location(0) vec4<f32> {
    // What is below the horizon is behind the world, also where the land ends
    // before the horizon does.
    if in.dir.y < 0.0 {
        discard;
    }
    // Eight cells a side, as a block's texture has its own.
    let cell = vec2<u32>(clamp(floor((in.uv * 0.5 + 0.5) * 8.0), vec2(0.0), vec2(7.0)));
    let edge = any(cell == vec2(0u)) || any(cell == vec2(7u));
    let dark = share(scramble(cell.y * 8u + cell.x + 40u)) < 0.22;
    var color = sky.sun_color.rgb * select(vec3(1.0), vec3(1.0, 0.86, 0.62), edge);
    if in.moon == 1u {
        color = MOON_COLOR * select(1.0, 0.68, dark);
    }
    if CLOUDS {
        let dir = normalize(in.dir);
        let air = sky_colour(dir);
        // A cloud far off is thin on the map, for the haze before it; the sun's
        // face shone through as a square.
        let here = clouds_in(dir);
        let hidden = smoothstep(0.30, 0.75, here.a);
        color = behind_clouds(mix(color, air + halo(dir), hidden), air, dir, here);
    }
    return vec4(color, 1.0);
}

// Half a star's side, as a tangent: three pixels across at 1080p with a
// 60-degree view. Smaller than a pixel it would blink as the view turns.
const STAR_HALF: f32 = 0.0015;

// Where each star stands, and how much of it is seen at the map's moment.
@compute @workgroup_size(64)
fn cs_stars(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= arrayLength(&stars) {
        return;
    }
    // Evenly over the whole sphere, by whole numbers only up to here.
    let a = scramble(id.x);
    let b = scramble(a);
    let c = scramble(b);
    let z = 1.0 - 2.0 * share(a);
    let round = 6.2831853 * share(b);
    let r = sqrt(max(1.0 - z * z, 1e-6));
    let at = vec3(r * cos(round), r * sin(round), z);
    let dir = turned(at);
    // Many faint ones and a few bright. Low ones are lost in the haze.
    let bright = 0.12 + 0.88 * pow(share(c), 4.0);
    var seen = sky.turn[0].w * bright * smoothstep(0.02, 0.25, dir.y);
    if CLOUDS {
        // Thinly covered is covered: a star is a point, and shone through the
        // soft half of every heap.
        let before = clouds_in(dir);
        seen *= (1.0 - smoothstep(0.12, 0.60, before.a)) * (1.0 - before.b) * (1.0 - before.b);
    }
    let color = mix(vec3(1.0, 0.86, 0.72), vec3(0.75, 0.86, 1.0), share(scramble(c)));
    stars[id.x] = Star(vec4(at, STAR_HALF / r), vec4(color, seen));
}

fn turned(at: vec3<f32>) -> vec3<f32> {
    return mat3x3(sky.turn[0].xyz, sky.turn[1].xyz, sky.turn[2].xyz) * at;
}

struct StarOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) @interpolate(flat) color: vec4<f32>,
};

@vertex
fn vs_star(
    @builtin(vertex_index) v: u32,
    // A `Star`.
    @location(0) at: vec4<f32>,
    @location(1) color: vec4<f32>,
) -> StarOut {
    // It keeps its side to the axis it turns about.
    let side = vec3(at.y, -at.x, 0.0) * at.w;
    let uv = corner(v);
    var out: StarOut;
    out.pos = far_off(turned(at.xyz + side * uv.x + cross(side, at.xyz) * uv.y));
    if color.a <= 0.0 {
        // Under the horizon or behind a cloud: nowhere on the screen.
        out.pos = vec4(0.0, 0.0, -1.0, 1.0);
    }
    out.color = color;
    return out;
}

@fragment
fn fs_star(in: StarOut) -> @location(0) vec4<f32> {
    return in.color;
}

struct SkyOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) there: vec2<f32>,
    @location(1) dir: vec3<f32>,
};

// The finished sky, drawn as the octahedron its map is laid flat from
// (`dome.wgsl`): four faces from the horizon up, and under each a wall straight
// down. Over all of them the place on the map runs evenly, so it reaches a pixel
// by itself, and a pixel of sky is one sample.
@vertex
fn vs_sky(@builtin(vertex_index) v: u32) -> SkyOut {
    var level = array<vec2<f32>, 4>(
        vec2(1.0, 0.0), vec2(0.0, 1.0), vec2(-1.0, 0.0), vec2(0.0, -1.0),
    );
    // A quarter's nine corners: on its left or its right, and on the horizon
    // (0), overhead (1) or under it (2).
    var part = array<vec2<u32>, 9>(
        vec2(0u, 0u), vec2(1u, 0u), vec2(0u, 1u),
        vec2(0u, 0u), vec2(1u, 0u), vec2(0u, 2u),
        vec2(1u, 0u), vec2(1u, 2u), vec2(0u, 2u),
    );
    let which = part[v % 9u];
    let out_there = level[(v / 9u + which.x) % 4u];
    var dir = vec3(out_there.x, 0.0, out_there.y);
    var out: SkyOut;
    out.there = dome_place(dir);
    if which.y == 1u {
        // What was overhead at the map's moment, the wind has carried on.
        dir = vec3(-sky.drawn.z, 1.0, -sky.drawn.w);
        out.there = vec2(0.5);
    } else if which.y == 2u {
        dir.y = -sky.drawn.x;
    }
    out.pos = far_off(dir);
    out.dir = dir;
    return out;
}

// Under the horizon the map has only the horizon's own texel, with the light
// round a low sun and what clouds stand there, and would run them straight down
// in a column. There the sky goes over into the haze's colour, as fast as the
// light round the sun ends (`halo`). Land covers nearly all of those pixels.
@fragment
fn fs_sky(in: SkyOut) -> @location(0) vec4<f32> {
    var colour = textureSampleLevel(whole, clouds_sampler, in.there, 0.0).rgb;
    if in.dir.y < 0.0 {
        let dir = normalize(in.dir);
        colour = mix(colour, sky_colour(dir), smoothstep(0.0, 0.03, -dir.y));
    }
    return vec4(colour, 1.0);
}

// The light close round the sun, and at night round the moon. The sky's alone,
// and not the haze's: before a low sun land stands dark against it.
fn halo(dir: vec3<f32>) -> vec3<f32> {
    let near = max(dot(dir, sky.sun.xyz), 0.0);
    let near8 = near * near * near * near * near * near * near * near;
    let near32 = near8 * near8 * near8 * near8;
    let near512 = pow(near32, 16.0);
    var light = sky.sun_color.rgb * (sky.sun_color.w * (0.32 * near32 + 0.40 * near512));
    if sky.turn[0].w > 0.0 {
        let to_moon = max(dot(dir, sky.moon.xyz), 0.0);
        light += MOONLIGHT * (sky.turn[0].w * (0.030 * pow(to_moon, 20.0) + 0.12 * pow(to_moon, 300.0)));
    }
    return light * smoothstep(-0.03, 0.0, dir.y);
}

// What far land fades to (`sky_colour.wgsl`), so its end does not show, with
// the light round the sun and the moon, and the clouds before it.
//
// The map holds the colours as the screen does, in 256 steps. Of a colour that
// runs slowly over the sky the edges between two steps would show, so each texel
// is up to half a step up or down by its place: `noise` is Jimenez's gradient
// noise, even over every few of them. Only where the sky is bare: a cloud hides
// the edges by itself, and noise is what a graphics chip packs worst, so every
// pixel of it costs more to keep.
@compute @workgroup_size(8, 8)
fn cs_sky(@builtin(global_invocation_id) id: vec3<u32>) {
    let at = vec2(id.x, id.y + u32(sky.drawn.y));
    let dir = dome_direction((vec2<f32>(at) + 0.5) / vec2<f32>(textureDimensions(next_whole)));
    var colour = sky_colour(dir) + halo(dir);
    var bare = 1.0;
    if CLOUDS {
        let here = clouds_in(dir);
        colour = behind_clouds(colour, colour, dir, here);
        bare = 1.0 - smoothstep(0.0, 0.1, here.a + here.b);
    }
    let noise = fract(52.9829189 * fract(dot(vec2<f32>(at), vec2(0.06711056, 0.00583715))));
    textureStore(next_whole, at, vec4(encoded(colour) + bare * (noise - 0.5) / 255.0, 1.0));
}

fn encoded(linear: vec3<f32>) -> vec3<f32> {
    return select(
        1.055 * pow(linear, vec3(1.0 / 2.4)) - 0.055,
        12.92 * linear,
        linear <= vec3(0.0031308),
    );
}
