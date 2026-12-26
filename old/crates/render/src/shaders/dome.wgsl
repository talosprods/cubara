// The sky's dome on a square picture: straight up in its middle, the horizon
// along its four sides (an octahedron's upper half laid flat). A part of the
// sky takes about as much of it wherever it stands.

fn dome_place(dir: vec3<f32>) -> vec2<f32> {
    let flat_out = dir.xz / (abs(dir.x) + abs(dir.z) + max(dir.y, 0.0));
    return vec2(flat_out.x + flat_out.y, flat_out.x - flat_out.y) * 0.5 + 0.5;
}

fn dome_direction(place: vec2<f32>) -> vec3<f32> {
    let p = place * 2.0 - 1.0;
    let flat_out = vec2(p.x + p.y, p.x - p.y) * 0.5;
    return normalize(vec3(flat_out.x, 1.0 - abs(flat_out.x) - abs(flat_out.y), flat_out.y));
}
