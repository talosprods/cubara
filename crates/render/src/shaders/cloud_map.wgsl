// The clouds over the whole sky at one moment, drawn a few small tiles a frame
// into a map of the dome (`clouds.rs`, `dome.wgsl`). The map holds no colour
// but shares, so that the hour's colours can glide in every frame:
//
//   .r the heaps' light: how much of their light side shows here
//   .g their shade: how much light of the sky shows on them here
//   .b how much the high veils cover
//   .a how much the heaps cover, by which .r and .g are already multiplied
//
// A length of 1 here is the height of the heaps' flat base above the eye. All
// that has no other reason is chosen by eye, from pictures.

struct Weather {
    // .xy how far the wind has carried them, in lengths of the noise; .z how
    // far they have grown up through it; .w how much of the sky they take.
    heaps: vec4<f32>,
    veils: vec4<f32>,
    // Toward the light that falls on them, a little under a low sun: it
    // lights them from below.
    light: vec4<f32>,
    // .x the first tile to draw.
    tiles: vec4<u32>,
};

@group(0) @binding(0) var<uniform> weather: Weather;
@group(0) @binding(1) var noise: texture_3d<f32>;
@group(0) @binding(2) var noise_sampler: sampler;
@group(0) @binding(3) var map_out: texture_storage_2d<rgba8unorm, write>;

const TILE: u32 = 32u;

// The noise repeats after this far, and its fine part this many times in that.
const PERIOD: f32 = 2.4;
const DETAIL: f32 = 4.0;
// How high the heaps grow, how thick their stuff is, and over how much noise
// it goes from nothing to full.
const HIGHEST: f32 = 1.625;
const THICK: f32 = 30.0;
const EDGE: f32 = 0.42;
// How much the fine noise takes off.
const WORN: f32 = 0.85;

// The way through the heaps: at most this long, in so many strides, and so
// many small steps to a stride where there is cloud.
const REACH: f32 = 7.0;
const STRIDES: f32 = 40.0;
const SMALL: i32 = 5;
const MOST_STEPS: i32 = 120;
const TO_THE_LIGHT: i32 = 6;

const VEILS_AT: f32 = 3.6;
const VEIL_PERIOD: f32 = 10.0;

fn noise_at(p: vec3<f32>) -> vec4<f32> {
    return textureSampleLevel(noise, noise_sampler, p, 0.0);
}

// The heaps without their fine edge: .x how thick, 0..1, .y how high in the
// heap that is, 0 at its base, 1 at its top.
fn heap(p: vec3<f32>) -> vec2<f32> {
    let at = p.xz / PERIOD + weather.heaps.xy;
    // Groups with open sky between, and higher ones among lower. All parts of
    // 32, the length after which the wind's way starts again.
    let group = noise_at(vec3(at.x * 0.3125, 0.37 + weather.veils.z, at.y * 0.3125)).a;
    let covered = clamp(weather.heaps.w + (group - 0.5) * 1.15, 0.0, 1.0);
    let tall = noise_at(vec3(at.x * 0.21875 + 0.5, 0.81, at.y * 0.21875)).a;
    let top = HIGHEST / 1.3 * (0.30 + smoothstep(0.35, 0.75, tall))
        * (0.40 + 0.60 * smoothstep(0.1, 0.8, covered));
    let high = (p.y - 1.0) / top;
    if high <= 0.0 || high >= 1.0 {
        return vec2(0.0, high);
    }
    let grown = covered * smoothstep(0.0, 0.08, high) * (1.0 - 0.80 * smoothstep(0.25, 1.0, high));
    let shape = noise_at(vec3(at.x, p.y / PERIOD + weather.heaps.z, at.y)).r;
    return vec2(clamp((shape - (1.0 - grown * 0.92)) / EDGE, 0.0, 1.0), high);
}

// The same with it: round billows above, torn wisps at the base. Far off, `fine`
// 0, it is finer than the map shows, and the mean stands in.
fn cloud(p: vec3<f32>, fine: f32) -> vec2<f32> {
    let whole = heap(p);
    if whole.x <= 0.0 {
        return whole;
    }
    var billows = 0.45;
    if fine > 0.0 {
        let at = p.xz / PERIOD + weather.heaps.xy;
        let detail = noise_at(vec3(at.x, p.y / PERIOD + weather.heaps.z, at.y) * DETAIL);
        billows = mix(billows, detail.g * 0.65 + detail.b * 0.35, fine);
    }
    let worn = mix(billows, 1.0 - billows, clamp(whole.y * 6.0, 0.0, 1.0)) * WORN;
    return vec2(clamp((whole.x - worn) / (1.0 - worn), 0.0, 1.0), whole.y);
}

// How much of the light reaches `p` through the cloud before it. Light that is
// scattered on the way still arrives, so a thick cloud is grey and not black.
fn light_at(p: vec3<f32>, fine: f32) -> f32 {
    var thick = 0.0;
    var piece = 0.03;
    var gone = 0.0;
    for (var i = 0; i < TO_THE_LIGHT; i++) {
        let at = p + weather.light.xyz * (gone + piece * 0.5);
        if i < 3 {
            thick += cloud(at, fine).x * piece;
        } else {
            thick += heap(at).x * piece;
        }
        gone += piece;
        piece *= 1.9;
    }
    thick *= THICK;
    return max(exp(-thick), 0.55 * exp(-0.22 * thick));
}

// The heaps along `dir`: light, shade and cover.
fn heaps_in(dir: vec3<f32>, start: f32) -> vec3<f32> {
    let enter = 1.0 / dir.y;
    let leave = min((1.0 + HIGHEST) / dir.y, enter + REACH);
    let stride = (leave - enter) / STRIDES;
    let small = stride / f32(SMALL);
    var t = enter + stride * start;
    var close = 0;
    var through = 1.0;
    var light = 0.0;
    var shade = 0.0;
    var way = 0.0;
    for (var i = 0; i < MOST_STEPS; i++) {
        if t >= leave || through < 0.012 {
            break;
        }
        let p = dir * t;
        let fine = 1.0 - smoothstep(5.0, 14.0, t);
        let here = cloud(p, fine);
        if here.x <= 0.002 {
            if close > 0 {
                close -= 1;
                t += small;
            } else {
                t += stride;
            }
            continue;
        }
        if close == 0 {
            // Met one at a stride: back, and on in small steps.
            close = SMALL + 1;
            t = max(t - stride + small, enter);
            continue;
        }
        close = SMALL + 1;
        let thick = here.x * THICK;
        let held = through * (1.0 - exp(-thick * small));
        // Less light comes back out of the thin edge than out of the body.
        let body = 1.0 - 0.55 * exp(-thick * 0.12);
        light += held * light_at(p, fine) * body;
        // The base sees the land, the top the open sky.
        shade += held * (0.40 + 0.60 * pow(here.y, 0.7));
        way += held * t;
        through *= exp(-thick * small);
        t += small;
    }
    let cover = 1.0 - through;
    if cover <= 0.0 {
        return vec3(0.0);
    }
    // Far ones sink into the haze.
    let seen = exp(-max(way / cover - 2.5, 0.0) / 11.0) * smoothstep(0.02, 0.07, dir.y);
    return vec3(light, shade, cover) * seen;
}

// The high veils: thin, so one look through them is enough. Their streaks run
// one way, bent a little.
fn veils_in(dir: vec3<f32>) -> f32 {
    let t = VEILS_AT / dir.y;
    let v = dir.xz * t / VEIL_PERIOD + weather.veils.xy;
    // Along the streaks and across them, in steps that fit the noise after 32
    // lengths: nothing jumps where the wind's way starts again.
    let along = (2.0 * v.x + v.y) / 32.0;
    let across = (2.0 * v.y - v.x) / 32.0;
    let bend = (noise_at(vec3(along * 5.0, 0.2, across * 5.0)).a - 0.5) * 0.028;
    let group = noise_at(vec3(along * 4.0 + 0.1, 0.45 + weather.veils.z, across * 4.0)).a - 0.5;
    let fray = (noise_at(vec3(along * 16.0, 0.7, across * 16.0)).a - 0.5) * 0.0056;
    let across_bent = across + bend;
    let streaks = (noise_at(vec3(along * 5.0, 0.3, across_bent * 22.0)).a - 0.5) * 0.55
        + (noise_at(vec3(along * 8.0, 0.9, across_bent * 49.0)).a - 0.5) * 0.30
        + (noise_at(vec3(along * 16.0, 0.6, (across_bent + fray) * 124.0)).a - 0.5) * 0.22;
    let thin = smoothstep(-0.06, 0.42, streaks + group * 0.62 + (weather.veils.w - 0.5) * 0.6);
    let seen = exp(-max(1.0 / dir.y - 2.0, 0.0) / 14.0) * smoothstep(0.02, 0.09, dir.y);
    return pow(thin, 1.3) * seen * 0.8;
}

@compute @workgroup_size(8, 8, 1)
fn cs_map(
    @builtin(local_invocation_id) local: vec3<u32>,
    @builtin(workgroup_id) group: vec3<u32>,
) {
    let size = textureDimensions(map_out);
    let tile = weather.tiles.x + group.z;
    let across = size.x / TILE;
    let corner = vec2(tile % across, tile / across) * TILE;
    let texel = corner + group.xy * 8u + local.xy;
    let dir = dome_direction((vec2<f32>(texel) + 0.5) / vec2<f32>(size));
    // Another start on every texel, the same in every map: it neither shows as
    // bands nor flickers.
    let start = fract(52.9829189 * fract(dot(vec2<f32>(texel), vec2(0.06711056, 0.00583715))));
    var out = vec4(0.0);
    if dir.y > 0.02 {
        let heaps = heaps_in(dir, start);
        out = vec4(heaps.x, heaps.y, veils_in(dir), heaps.z);
    }
    // Half a step of 256 up or down, or the soft slopes would have edges.
    let rough = (share(scramble(texel.x + scramble(texel.y))) - 0.5) / 255.0;
    textureStore(map_out, texel, clamp(out + rough * step(vec4(0.001), out), vec4(0.0), vec4(1.0)));
}
