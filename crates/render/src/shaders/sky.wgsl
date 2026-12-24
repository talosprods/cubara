// What stands in the sky (`sky_pass.rs`): the sun, the moon and the stars as
// square quads at the far plane, the air's colours behind them and the clouds
// before them. Drawn after everything opaque, where the depth is still the far
// plane's, so land covers it and no covered pixel is shaded.

struct SkyThings {
    // The direction through a pixel is ray[0] * x + ray[1] * y + ray[2], for
    // its place x, y in clip space (-1..1).
    ray: array<vec4<f32>, 3>,
    // .xyz toward it, .w half its side, as the tangent of the angle.
    sun: vec4<f32>,
    moon: vec4<f32>,
    // .w how bright the light round it is (`halo`).
    sun_color: vec4<f32>,
    // The stars' turn about the path's axis, as three columns; [0].w how
    // bright they are, 0 by day.
    turn: array<vec4<f32>, 3>,
    // The clouds' colours (`clouds.rs`): of the light on the heaps, .w how far
    // the second map has taken over from the first; of their shade; of the
    // veils.
    heap_light: vec4<f32>,
    heap_shade: vec4<f32>,
    veil: vec4<f32>,
    // How far the wind has carried them since the first map's moment (.xy) and
    // since the second's (.zw), in heights of their base.
    way: vec4<f32>,
    // Toward the sun or the moon, whichever lights them.
    lit_by: vec4<f32>,
};

@group(1) @binding(0) var<uniform> sky: SkyThings;
// Two maps of the clouds (`cloud_map.wgsl`), the one going over into the other.
@group(1) @binding(1) var clouds_from: texture_2d<f32>;
@group(1) @binding(2) var clouds_to: texture_2d<f32>;
@group(1) @binding(3) var clouds_sampler: sampler;

// Whether there are any. Without them nothing here reads a map.
override CLOUDS: bool = false;
// The style study: 0 soft, 1 large pixels, 2 flat blocks.
override STYLE: u32 = 0u;

fn in_pixels(dir: vec3<f32>) -> vec3<f32> {
    let a = abs(dir);
    let m = max(a.x, max(a.y, a.z));
    let on = dir / m;
    let cell = (floor(on * 57.0) + 0.5) / 57.0;
    return normalize(select(cell, on, a >= vec3(m)));
}

fn lattice(p: vec2<f32>, salt: u32) -> f32 {
    let c = vec2<i32>(floor(p));
    let f = fract(p);
    let k = f * f * (3.0 - 2.0 * f);
    let at = vec4(
        share(scramble(u32(c.x + 9000) + scramble(u32(c.y + 9000) + salt))),
        share(scramble(u32(c.x + 9001) + scramble(u32(c.y + 9000) + salt))),
        share(scramble(u32(c.x + 9000) + scramble(u32(c.y + 9001) + salt))),
        share(scramble(u32(c.x + 9001) + scramble(u32(c.y + 9001) + salt))),
    );
    return mix(mix(at.x, at.y, k.x), mix(at.z, at.w, k.x), k.y);
}

fn block_there(cell: vec2<f32>) -> bool {
    return lattice(cell / 8.0, 3u) * 0.62 + lattice(cell / 3.0, 5u) * 0.38 > 0.57;
}

// Flat clouds of square blocks, all of one height. .rgb what shows, .a cover.
fn blocks_in(dir: vec3<f32>) -> vec4<f32> {
    if dir.y < 0.02 {
        return vec4(0.0);
    }
    let size = 0.15;
    var t = 1.0 / dir.y;
    let leave = 1.06 / dir.y;
    var face = 0.70;
    var cell = floor(dir.xz * t / size);
    let steps = sign(dir.xz);
    for (var i = 0; i < 64; i++) {
        if block_there(cell) {
            let light = min(sky.heap_light.rgb + sky.heap_shade.rgb * 0.35, vec3(1.0)) * face;
            let seen = exp(-max(t - 3.0, 0.0) / 9.0) * smoothstep(0.02, 0.07, dir.y);
            return vec4(light, 0.86 * seen);
        }
        let next = (cell + max(steps, vec2(0.0))) * size / dir.xz;
        if min(next.x, next.y) > leave {
            break;
        }
        if next.x < next.y {
            cell.x += steps.x;
            t = next.x;
            face = select(0.82, 0.96, steps.x * sky.lit_by.x < 0.0);
        } else {
            cell.y += steps.y;
            t = next.y;
            face = select(0.78, 0.90, steps.y * sky.lit_by.z < 0.0);
        }
    }
    return vec4(0.0);
}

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
        sky.heap_light.w,
    );
}

// How much of its light a cloud sends on nearly the way it came: 1 aside, much
// more before the light itself (Henyey and Greenstein).
fn sent_on(toward: f32, g: f32) -> f32 {
    let d = 1.0 + g * g - 2.0 * g * toward;
    return (1.0 - g * g) / (d * sqrt(d));
}

// `behind` with the clouds in front of it; `air` is the clear sky's colour in
// that direction, and some of it stands before them too.
fn behind_clouds(behind: vec3<f32>, air: vec3<f32>, seen_in: vec3<f32>) -> vec3<f32> {
    if STYLE == 2u {
        let block = blocks_in(seen_in);
        return mix(behind, block.rgb, block.a);
    }
    var dir = seen_in;
    if STYLE == 1u {
        dir = in_pixels(dir);
    }
    let here = clouds_in(dir);
    let toward = dot(dir, sky.lit_by.xyz);
    let shine = 0.74 + 0.055 * sent_on(toward, 0.82) + 0.17 * sent_on(toward, 0.25);
    let veiled = mix(behind, sky.veil.rgb * shine, here.b);
    let shade = mix(sky.heap_shade.rgb, air, 0.25);
    return veiled * (1.0 - here.a) + sky.heap_light.rgb * (here.r * shine * 1.2) + shade * here.g;
}

struct ThingOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) dir: vec3<f32>,
    // -1..1 over the quad.
    @location(1) uv: vec2<f32>,
    @location(2) @interpolate(flat) color: vec4<f32>,
    // 0 the sun, 1 the moon, 2 a star.
    @location(3) @interpolate(flat) kind: u32,
};

const MOON_COLOR: vec3<f32> = vec3<f32>(0.55, 0.60, 0.72);
// The light round it.
const MOONLIGHT: vec3<f32> = vec3<f32>(0.24, 0.42, 0.95);
// Half a star's side, as a tangent: three pixels across at 1080p with a
// 60-degree view. Smaller than a pixel it would blink as the view turns.
const STAR_HALF: f32 = 0.0015;

@vertex
fn vs_thing(@builtin(vertex_index) v: u32, @builtin(instance_index) i: u32) -> ThingOut {
    var corners = array<vec2<f32>, 6>(
        vec2(-1.0, -1.0), vec2(1.0, -1.0), vec2(1.0, 1.0),
        vec2(-1.0, -1.0), vec2(1.0, 1.0), vec2(-1.0, 1.0),
    );
    let uv = corners[v];
    let axis = sky.turn[2].xyz;
    var out: ThingOut;
    var dir: vec3<f32>;
    var half_side: f32;
    if i == 0u {
        dir = sky.sun.xyz;
        half_side = sky.sun.w;
        out.color = vec4(sky.sun_color.rgb, 1.0);
    } else if i == 1u {
        dir = sky.moon.xyz;
        half_side = sky.moon.w;
        out.color = vec4(MOON_COLOR, 1.0);
    } else {
        // Evenly over the whole sphere, by whole numbers only up to here.
        let a = scramble(i);
        let b = scramble(a);
        let c = scramble(b);
        let z = 1.0 - 2.0 * share(a);
        let round = 6.2831853 * share(b);
        let r = sqrt(max(1.0 - z * z, 0.0));
        let at = vec3(r * cos(round), r * sin(round), z);
        dir = mat3x3(sky.turn[0].xyz, sky.turn[1].xyz, sky.turn[2].xyz) * at;
        half_side = STAR_HALF;
        // Many faint ones and a few bright. Low ones are lost in the haze.
        let bright = 0.12 + 0.88 * pow(share(c), 4.0);
        var seen = sky.turn[0].w * bright * smoothstep(0.02, 0.25, dir.y);
        if CLOUDS {
            let before = clouds_in(dir);
            seen *= (1.0 - before.a) * (1.0 - before.b);
        }
        out.color = vec4(mix(vec3(1.0, 0.86, 0.72), vec3(0.75, 0.86, 1.0), share(scramble(c))), seen);
    }
    // The square's sides. The sun and the moon stand upright, whichever way
    // they are looked at: they never pass overhead. A star keeps its side to
    // the axis it turns about; at the axis itself it takes any.
    let across = cross(dir, select(vec3(0.0, 1.0, 0.0), axis, i > 1u));
    let side = select(vec3(1.0, 0.0, 0.0), normalize(across), dot(across, across) > 1e-4);
    let other = cross(side, dir);
    out.dir = dir + (side * uv.x + other * uv.y) * half_side;
    // A direction, not a place: no translation. At the far plane exactly.
    let clip = frame.view_proj * vec4(out.dir, 0.0);
    out.pos = vec4(clip.xy, 0.0, clip.w);
    out.uv = uv;
    out.kind = min(i, 2u);
    return out;
}

@fragment
fn fs_thing(in: ThingOut) -> @location(0) vec4<f32> {
    // What is below the horizon is behind the world, also where the land ends
    // before the horizon does.
    if in.dir.y < 0.0 {
        discard;
    }
    var color = in.color;
    // Eight cells a side, as a block's texture has its own.
    let cell = vec2<u32>(clamp(floor((in.uv * 0.5 + 0.5) * 8.0), vec2(0.0), vec2(7.0)));
    if in.kind == 0u {
        let edge = any(cell == vec2(0u)) || any(cell == vec2(7u));
        color = vec4(color.rgb * select(vec3(1.0), vec3(1.0, 0.86, 0.62), edge), 1.0);
    } else if in.kind == 1u {
        let dark = share(scramble(cell.y * 8u + cell.x + 40u)) < 0.22;
        color = vec4(color.rgb * select(1.0, 0.68, dark), 1.0);
    }
    if CLOUDS && in.kind < 2u {
        let dir = normalize(in.dir);
        color = vec4(behind_clouds(color.rgb, sky_colour(dir), dir), 1.0);
    }
    return color;
}

struct GradientOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) dir: vec3<f32>,
};

@vertex
fn vs_gradient(@builtin(vertex_index) v: u32) -> GradientOut {
    // One triangle over the whole screen, at the far plane.
    let at = vec2(f32(v & 1u) * 4.0 - 1.0, f32(v >> 1u) * 4.0 - 1.0);
    var out: GradientOut;
    out.pos = vec4(at, 0.0, 1.0);
    out.dir = sky.ray[0].xyz * at.x + sky.ray[1].xyz * at.y + sky.ray[2].xyz;
    return out;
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

// Half a step of the screen's 256 up or down, by the pixel's place: a colour
// that runs slowly over the sky then has no edges between its steps. `noise`
// is Jimenez's gradient noise, even over every few pixels.
fn between_steps(colour: vec3<f32>, at: vec2<f32>) -> vec3<f32> {
    let noise = fract(52.9829189 * fract(dot(at, vec2(0.06711056, 0.00583715))));
    // One step on the screen in linear light: twice the root, near enough.
    return max(colour + (noise - 0.5) * (2.1 / 255.0) * sqrt(max(colour, vec3(1e-6))), vec3(0.0));
}

// What far land fades to (`sky_colour.wgsl`), so its end does not show.
@fragment
fn fs_gradient(in: GradientOut) -> @location(0) vec4<f32> {
    var dir = normalize(in.dir);
    if STYLE == 1u {
        dir = in_pixels(dir);
    }
    var colour = sky_colour(dir) + halo(dir);
    if CLOUDS {
        colour = behind_clouds(colour, colour, dir);
    }
    return vec4(between_steps(colour, in.pos.xy), 1.0);
}
