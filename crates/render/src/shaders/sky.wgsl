// What stands in the sky (`sky_pass.rs`): the sun, the moon and the stars as
// square quads at the far plane, and the colour gradient behind them. Drawn
// after everything opaque, where the depth is still the far plane's, so land
// covers it and no covered pixel is shaded.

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
};

@group(1) @binding(0) var<uniform> sky: SkyThings;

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
// Half a star's side, as a tangent: three pixels across at 1080p with a
// 60-degree view. Smaller than a pixel it would blink as the view turns.
const STAR_HALF: f32 = 0.0015;

// One step of PCG, on whole numbers: the same stars on every graphics card.
fn scramble(v: u32) -> u32 {
    let state = v * 747796405u + 2891336453u;
    let word = ((state >> ((state >> 28u) + 4u)) ^ state) * 277803737u;
    return (word >> 22u) ^ word;
}

fn share(v: u32) -> f32 {
    return f32(v >> 8u) / 16777216.0;
}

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
        let seen = sky.turn[0].w * bright * smoothstep(0.02, 0.25, dir.y);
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

// The light close round the sun. The sky's alone, and not the haze's: before a
// low sun land stands dark against it.
fn halo(dir: vec3<f32>) -> vec3<f32> {
    let near = max(dot(dir, sky.sun.xyz), 0.0);
    let near8 = near * near * near * near * near * near * near * near;
    let near32 = near8 * near8 * near8 * near8;
    let near512 = pow(near32, 16.0);
    return sky.sun_color.rgb
        * (sky.sun_color.w * (0.32 * near32 + 0.40 * near512) * smoothstep(-0.03, 0.0, dir.y));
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
    let dir = normalize(in.dir);
    return vec4(between_steps(sky_colour(dir) + halo(dir), in.pos.xy), 1.0);
}
