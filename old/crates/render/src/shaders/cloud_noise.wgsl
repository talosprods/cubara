// The block of noise the clouds are cut from (`clouds.rs`), a few layers a
// frame, once. It repeats without a seam on every side.
//
// .r where the heaps are: soft noise made round. .g billows, .b finer ones.
// .a soft noise: where the groups of clouds are, and the veils' streaks.

@group(0) @binding(0) var noise_out: texture_storage_3d<rgba8unorm, write>;
@group(0) @binding(1) var<uniform> first_layer: vec4<u32>;

// The chance of one cell, the block being `cells` of them wide.
fn cell_chance(cell: vec3<i32>, cells: i32, salt: u32) -> u32 {
    let c = vec3<u32>(((cell % cells) + cells) % cells);
    return scramble(c.x + salt * 4096u + scramble(c.y + 977u + scramble(c.z + 33391u)));
}

// Round spots, a point in every cell: 1 at a point, 0 a cell away from all.
fn spots(at: vec3<f32>, cells: i32, salt: u32) -> f32 {
    let p = at * f32(cells);
    let cell = vec3<i32>(floor(p));
    let within = p - floor(p);
    var nearest = 9.0;
    for (var z = -1; z <= 1; z++) {
        for (var y = -1; y <= 1; y++) {
            for (var x = -1; x <= 1; x++) {
                let next = vec3(x, y, z);
                let a = cell_chance(cell + next, cells, salt);
                let b = scramble(a);
                let off = vec3<f32>(next) + vec3(share(a), share(b), share(scramble(b))) - within;
                nearest = min(nearest, dot(off, off));
            }
        }
    }
    return 1.0 - min(sqrt(nearest), 1.0);
}

// A slope of its own at every corner of the cells, and smooth between them.
fn slopes(at: vec3<f32>, cells: i32, salt: u32) -> f32 {
    let p = at * f32(cells);
    let cell = vec3<i32>(floor(p));
    let within = p - floor(p);
    let k = within * within * within * (within * (within * 6.0 - 15.0) + 10.0);
    var sum = 0.0;
    for (var i = 0; i < 8; i++) {
        let corner = vec3(i & 1, (i >> 1u) & 1, i >> 2u);
        let chance = cell_chance(cell + corner, cells, salt);
        let up = share(chance) * 2.0 - 1.0;
        let round = share(scramble(chance)) * 6.2831853;
        let level = sqrt(max(1.0 - up * up, 0.0));
        let slope = vec3(level * cos(round), level * sin(round), up);
        let far = vec3<f32>(corner);
        let weight = mix(1.0 - k, k, far);
        sum += dot(slope, within - far) * weight.x * weight.y * weight.z;
    }
    return sum;
}

fn soft(at: vec3<f32>, cells: i32, salt: u32) -> f32 {
    let sum = slopes(at, cells, salt)
        + slopes(at, cells * 2, salt + 1u) * 0.5
        + slopes(at, cells * 4, salt + 2u) * 0.25;
    return clamp(sum * 0.75 + 0.5, 0.0, 1.0);
}

@compute @workgroup_size(8, 8, 1)
fn cs_noise(@builtin(global_invocation_id) id: vec3<u32>) {
    let texel = vec3(id.xy, id.z + first_layer.x);
    let at = (vec3<f32>(texel) + 0.5) / vec3<f32>(textureDimensions(noise_out));
    let spots4 = spots(at, 4, 21u);
    let spots8 = spots(at, 8, 22u);
    let spots16 = spots(at, 16, 23u);
    let spots32 = spots(at, 32, 24u);
    // The soft noise raised where the spots are: heaps, not smears.
    let low = spots4 * 0.625 + spots8 * 0.25 + spots16 * 0.125 - 1.0;
    let heaps = clamp((soft(at, 4, 11u) - low) / (1.0 - low), 0.0, 1.0);
    let billows = spots8 * 0.625 + spots16 * 0.25 + spots32 * 0.125;
    let fine = spots16 * 0.65 + spots32 * 0.35;
    textureStore(noise_out, texel, vec4(heaps, billows, fine, soft(at, 5, 31u)));
}
