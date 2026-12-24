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
    // Toward the sun or the moon itself.
    toward: vec4<f32>,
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
// many small steps to a stride where there is cloud. It ends before MOST_STEPS:
// all of it in small steps, and one step back for every stride.
const REACH: f32 = 7.0;
const STRIDES: f32 = 40.0;
const SMALL: i32 = 5;
const MOST_STEPS: i32 = 240;
const TO_THE_LIGHT: i32 = 6;

// How much of a heap's light follows its lumps: with 0 the flat base over a
// setting sun is one even red.
const RELIEF: f32 = 0.9;

const VEILS_AT: f32 = 3.6;
const VEIL_PERIOD: f32 = 10.0;
// The most a veil covers. More, and the thick part of one is a white patch.
const VEIL_MOST: f32 = 0.72;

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

// How thick a heap that is `whole` at `p` still is once its edge is worn: round
// billows above, torn wisps at the base. Far off, `fine` 0, that is finer than
// the map shows, and the mean stands in.
fn worn(p: vec3<f32>, whole: vec2<f32>, fine: f32) -> f32 {
    if whole.x <= 0.0 {
        return 0.0;
    }
    var billows = 0.45;
    if fine > 0.0 {
        let at = p.xz / PERIOD + weather.heaps.xy;
        let detail = noise_at(vec3(at.x, p.y / PERIOD + weather.heaps.z, at.y) * DETAIL);
        billows = mix(billows, detail.g * 0.65 + detail.b * 0.35, fine);
    }
    let off = mix(billows, 1.0 - billows, clamp(whole.y * 6.0, 0.0, 1.0)) * WORN;
    return clamp((whole.x - off) / (1.0 - off), 0.0, 1.0);
}

// How much of the light reaches `p`, where the cloud is `here` thick, through
// the cloud before it. Light that is scattered on the way still arrives, so a
// thick cloud is grey and not black. A slope that rises away from the light is
// lit, and one that rises toward it is not: that shows the lumps of a base the
// light only grazes.
fn light_at(p: vec3<f32>, here: f32, fine: f32) -> f32 {
    var thick = 0.0;
    var piece = 0.03;
    var gone = 0.0;
    var beside = 0.0;
    for (var i = 0; i < TO_THE_LIGHT; i++) {
        let at = p + weather.light.xyz * (gone + piece * 0.5);
        var there = heap(at);
        // Its edge matters close by alone.
        if i < 3 {
            there.x = worn(at, there, fine);
            beside = there.x;
        }
        thick += there.x * piece;
        gone += piece;
        piece *= 1.9;
    }
    thick *= THICK;
    let slope = clamp(0.5 + (here - beside) * 1.6, 0.0, 1.35);
    return max(exp(-thick), 0.55 * exp(-0.22 * thick)) * mix(1.0, slope, RELIEF);
}

// The heaps along `dir`: light, shade and cover. Long strides through the open
// sky, and small steps where a heap is by its whole shape: that is wider than
// what is left of it, so no stride passes over a thin edge.
fn heaps_in(dir: vec3<f32>, start: f32) -> vec3<f32> {
    let enter = 1.0 / dir.y;
    let leave = min((1.0 + HIGHEST) / dir.y, enter + REACH);
    let stride = (leave - enter) / STRIDES;
    let small = stride / f32(SMALL);
    // Close round the light a thin edge sends it on, and burns.
    let before_it = smoothstep(0.55, 0.97, dot(dir, weather.toward.xyz));
    var t = enter + small * start;
    // How many small steps are left until the next stride.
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
        let whole = heap(p);
        if close == 0 {
            if whole.x > 0.0 {
                close = SMALL;
                t = max(t - stride + small, enter);
            } else {
                t += stride;
            }
            continue;
        }
        close = select(close - 1, SMALL, whole.x > 0.0);
        let fine = 1.0 - smoothstep(5.0, 14.0, t);
        let here = worn(p, whole, fine);
        if here > 0.002 {
            let thick = here * THICK;
            let held = through * (1.0 - exp(-thick * small));
            // Less light comes back out of the thin edge than out of the body.
            let body = 1.0 - 0.55 * exp(-thick * 0.12) * (1.0 - before_it);
            light += held * light_at(p, here, fine) * body;
            // The base sees the land, the top the open sky.
            shade += held * (0.40 + 0.60 * pow(whole.y, 0.7));
            way += held * t;
            through *= exp(-thick * small);
        }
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

fn wave(turns: f32) -> f32 {
    return sin(6.2831853 * turns);
}

// The high veils: thin, so one look through them is enough. Patches of fibres
// that run one way, bent a little. The fibres are a share of what the patch
// covers, so they show in the thick of it as well.
fn veils_in(dir: vec3<f32>) -> f32 {
    let t = VEILS_AT / dir.y;
    let v = dir.xz * t / VEIL_PERIOD + weather.veils.xy;
    // Along the streaks and across them, in steps that fit the noise after 32
    // lengths: nothing jumps where the wind's way starts again.
    let along = (2.0 * v.x + v.y) / 32.0;
    let across = (2.0 * v.y - v.x) / 32.0;
    // Bent by waves and not by the noise: 1 of 255 of that is more than a texel
    // of the finest streaks, and they would bend in steps.
    let bend = 0.016 * (0.17 * wave(along * 7.0 + across * 4.0 + 0.10)
        + 0.14 * wave(across * 9.0 - along * 5.0 + 0.37)
        + 0.10 * wave(along * 11.0 - across * 6.0 + 0.71)
        + 0.07 * wave(along * 3.0 - across * 13.0 + 0.23)
        + 0.05 * wave(along * 17.0 + across * 8.0 + 0.55));
    let group = noise_at(vec3(along * 5.0 + 0.1, 0.45 + weather.veils.z, across * 5.0)).a - 0.5;
    let fray = (noise_at(vec3(along * 16.0, 0.7, across * 16.0)).a - 0.5) * 0.0056;
    let across_bent = across + bend;
    let streaks = noise_at(vec3(along * 9.0, 0.3, across_bent * 24.0)).a - 0.5;
    let threads = (noise_at(vec3(along * 16.0, 0.9, across_bent * 56.0)).a - 0.5) * 1.7
        + (noise_at(vec3(along * 34.0, 0.6, (across_bent + fray) * 136.0)).a - 0.5) * 1.3;
    let patch_ = smoothstep(-0.05, 0.42, group * 0.95 + (streaks + weather.veils.w - 0.5) * 0.6);
    let seen = exp(-max(1.0 / dir.y - 2.0, 0.0) / 14.0) * smoothstep(0.02, 0.09, dir.y);
    return patch_ * mix(0.18, 1.0, clamp(0.5 + threads, 0.0, 1.0)) * seen * VEIL_MOST;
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
    // bands nor flickers. A quarter of a step apart is enough for that; a whole
    // one showed as rows of dots in the thin lit clouds.
    let even = fract(52.9829189 * fract(dot(vec2<f32>(texel), vec2(0.06711056, 0.00583715))));
    let start = 0.375 + 0.25 * even;
    var out = vec4(0.0);
    if dir.y > 0.02 {
        let heaps = heaps_in(dir, start);
        out = vec4(heaps.x, heaps.y, veils_in(dir), heaps.z);
    }
    // Half a step of 256 up or down, or the soft slopes would have edges.
    let rough = (share(scramble(texel.x + scramble(texel.y))) - 0.5) / 255.0;
    textureStore(map_out, texel, clamp(out + rough * step(vec4(0.001), out), vec4(0.0), vec4(1.0)));
}
