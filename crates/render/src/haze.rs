//! Exponential height haze: the CPU reference for `shaders/haze.wgsl`.
//!
//! Extinction is `sigma(y) = density * exp(-y / scale_height)`; the optical
//! depth from the eye `e` to a point `p` at distance `d` is
//! `tau = density * d * exp(-e.y / H) * g(delta)` with `delta = (p.y - e.y) / H`
//! and `g(delta) = (1 - exp(-delta)) / delta`. `amount = 1 - exp(-tau)`.
//!
//! This function mirrors the WGSL line for line; the tests below run on the
//! CPU, so the model is pinned with no GPU. The shader sources that include
//! the WGSL are defined here, once, as consts -- with `morph.wgsl`, the
//! distance morph's factor, which the terrain and the trees share. Every
//! scene shader starts with `frame.wgsl`, the one declaration of the frame's
//! uniform, and lights with `face.wgsl`'s `face_light`.

/// A face's light and a block's crack seal (`face.wgsl`), defined once and
/// prepended to every scene shader.
#[cfg(test)]
pub(crate) const FACE_WGSL: &str = include_str!("shaders/face.wgsl");
/// `haze.wgsl`, `face.wgsl`, `morph.wgsl` and the packed vertex
/// (`vertex_decode.wgsl`) prepended to `mesh.wgsl`.
pub(crate) const MESH_WGSL: &str = concat!(
    include_str!("shaders/frame.wgsl"),
    include_str!("shaders/haze.wgsl"),
    include_str!("shaders/sky_colour.wgsl"),
    include_str!("shaders/face.wgsl"),
    include_str!("shaders/light.wgsl"),
    include_str!("shaders/morph.wgsl"),
    include_str!("shaders/vertex_decode.wgsl"),
    include_str!("shaders/mesh.wgsl")
);
/// The voxel water's shader (issue #341; `water.wgsl`): the haze, a face's
/// light and the packed vertex prepended, as they are to `mesh.wgsl` -- one
/// definition of each, read by both (decision 4). The morph's metric too
/// (`morph.wgsl`): water's daylight turns into the level above's by it, as
/// the land's does (`light_turned`). And the lamp's light (`lamp.wgsl`), which
/// is worked out in the vertex stage and fades over the same band, and reaches
/// the pixel in the slot the alpha has (`alpha_or_lamp`).
pub(crate) const WATER_WGSL: &str = concat!(
    include_str!("shaders/frame.wgsl"),
    include_str!("shaders/haze.wgsl"),
    include_str!("shaders/sky_colour.wgsl"),
    include_str!("shaders/face.wgsl"),
    include_str!("shaders/light.wgsl"),
    include_str!("shaders/morph.wgsl"),
    include_str!("shaders/lamp.wgsl"),
    include_str!("shaders/vertex_decode.wgsl"),
    include_str!("shaders/foam.wgsl"),
    include_str!("shaders/water.wgsl")
);

/// The drops over water that breaks (`drops.rs`).
pub(crate) const DROPS_WGSL: &str = concat!(
    include_str!("shaders/frame.wgsl"),
    include_str!("shaders/haze.wgsl"),
    include_str!("shaders/sky_colour.wgsl"),
    include_str!("shaders/face.wgsl"),
    include_str!("shaders/light.wgsl"),
    include_str!("shaders/foam.wgsl"),
    include_str!("shaders/drops.wgsl")
);
/// The dissolve's shader (issue #492; `dissolve.wgsl`): [`MESH_WGSL`] with
/// its two entry points made plain functions and a node's cover added to
/// what the vertex stage hands on, then `dissolve.wgsl`, whose entry points
/// call them. Made from `mesh.wgsl`'s text rather than by changing it, so
/// the pipeline every frame draws with is byte for byte what it was; each
/// edit must find its line exactly once, or `mesh.wgsl` has changed under
/// it (`the_dissolve_shader_is_mesh_wgsl_with_its_five_edits`).
pub(crate) fn dissolve_wgsl() -> String {
    let mut source = MESH_WGSL.to_string();
    for (from, to) in DISSOLVE_EDITS {
        assert_eq!(
            source.matches(from).count(),
            1,
            "mesh.wgsl no longer has exactly one `{from}`"
        );
        source = source.replacen(from, to, 1);
    }
    source + include_str!("shaders/dither.wgsl") + include_str!("shaders/dissolve.wgsl")
}

/// [`TREES_WGSL`] with the trees' dissolve (issue #492;
/// `tree_dissolve.wgsl`): a module of its own, so the resting trees' is what
/// it was.
pub(crate) fn tree_dissolve_wgsl() -> String {
    TREES_WGSL.to_string()
        + include_str!("shaders/dither.wgsl")
        + include_str!("shaders/tree_dissolve.wgsl")
}

/// [`TREES_WGSL`] with the haze at every pixel (#365; `trees_tried.wgsl`), for `--bench gate`
/// to hold beside it.
pub(crate) fn trees_tried_wgsl() -> String {
    TREES_WGSL.to_string() + include_str!("shaders/trees_tried.wgsl")
}

/// What lies on the floor, lit and hazed as the figures are, in the daylight
/// of the block it lies in (`light.wgsl`).
pub(crate) const FLOOR_WGSL: &str = concat!(
    include_str!("shaders/frame.wgsl"),
    include_str!("shaders/haze.wgsl"),
    include_str!("shaders/sky_colour.wgsl"),
    include_str!("shaders/face.wgsl"),
    include_str!("shaders/light.wgsl"),
    include_str!("shaders/morph.wgsl"),
    include_str!("shaders/lamp.wgsl"),
    include_str!("shaders/floor.wgsl")
);

/// [`dissolve_wgsl`]'s edits of [`MESH_WGSL`]: what to find, once, and what
/// to put there.
const DISSOLVE_EDITS: [(&str, &str); 5] = [
    ("@vertex", ""),
    ("fn vs_main(", "fn mesh_vertex("),
    ("@fragment", ""),
    (
        "fn fs_main(in: VsOut) -> @location(0) vec4<f32> {",
        "fn mesh_colour(in: VsOut) -> vec4<f32> {",
    ),
    (
        "@location(3) @interpolate(flat) layers: u32,",
        "@location(3) @interpolate(flat) layers: u32, @location(4) @interpolate(flat) cover: vec2<f32>,",
    ),
];
/// The lamp's shader (`docs/LIGHT.md` §6.4; `lamp.wgsl`): [`MESH_WGSL`] with
/// the lamp's light added to the light a corner hands to the pixel. Made from
/// `mesh.wgsl`'s text as the dissolve's is ([`dissolve_wgsl`]), and for the
/// same reason: only the nodes a lamp lights are drawn by it, and the
/// pipeline every other node is drawn with stays byte for byte what it was,
/// so a frame without a lamp pays nothing. The edit must find its line
/// exactly once (`the_lamp_shader_is_mesh_wgsl_with_its_one_edit`).
pub(crate) fn lamp_wgsl() -> String {
    let (from, to) = LAMP_EDIT;
    assert_eq!(
        MESH_WGSL.matches(from).count(),
        1,
        "mesh.wgsl no longer has exactly one `{from}`"
    );
    MESH_WGSL.replacen(from, to, 1) + include_str!("shaders/lamp.wgsl")
}

/// [`lamp_wgsl`]'s edit of [`MESH_WGSL`]: what to find, once, and what to put
/// there. In the vertex stage, into the three numbers that are the corner's
/// light already: the pixel is handed no more than without a lamp.
const LAMP_EDIT: (&str, &str) = (
    "    out.light = seen_light(sky, block_light(face)) * lit_ao;",
    "    out.light = seen_light(sky, block_light(face)) * lit_ao
        + lamp_colour(in.packed1, block_light(face), sky, lit_ao, light_turned(metric));",
);
/// `haze.wgsl`, `face.wgsl` and the far trees' fade by screen size
/// (`fade.wgsl`, the tint's, issue #433 item 1) prepended to `far.wgsl`.
pub(crate) const FAR_WGSL: &str = concat!(
    include_str!("shaders/frame.wgsl"),
    include_str!("shaders/haze.wgsl"),
    include_str!("shaders/sky_colour.wgsl"),
    include_str!("shaders/face.wgsl"),
    include_str!("shaders/fade.wgsl"),
    include_str!("shaders/far.wgsl")
);
/// `haze.wgsl`, `face.wgsl` and the fade by screen size (`fade.wgsl`)
/// prepended to `far_trees.wgsl` (issue #433 item 1).
pub(crate) const FAR_TREES_WGSL: &str = concat!(
    include_str!("shaders/frame.wgsl"),
    include_str!("shaders/haze.wgsl"),
    include_str!("shaders/sky_colour.wgsl"),
    include_str!("shaders/face.wgsl"),
    include_str!("shaders/fade.wgsl"),
    include_str!("shaders/far_trees.wgsl")
);
/// `haze.wgsl` prepended to `figure.wgsl`.
pub(crate) const FIGURE_WGSL: &str = concat!(
    include_str!("shaders/frame.wgsl"),
    include_str!("shaders/haze.wgsl"),
    include_str!("shaders/sky_colour.wgsl"),
    include_str!("shaders/face.wgsl"),
    include_str!("shaders/figure.wgsl")
);
/// `haze.wgsl` and `morph.wgsl` prepended to `trees.wgsl` (issue #332, R2;
/// the morph since #433: a tree rides the ground under it).
pub(crate) const TREES_WGSL: &str = concat!(
    include_str!("shaders/frame.wgsl"),
    include_str!("shaders/haze.wgsl"),
    include_str!("shaders/sky_colour.wgsl"),
    include_str!("shaders/face.wgsl"),
    include_str!("shaders/morph.wgsl"),
    include_str!("shaders/trees.wgsl")
);

/// `haze.wgsl`, `face.wgsl` and `morph.wgsl` prepended to `cover.wgsl`: the
/// cover pass of a node drawn late (issue #423, `crate::late`), lit and
/// placed as the terrain and the trees are.
pub(crate) const COVER_WGSL: &str = concat!(
    include_str!("shaders/frame.wgsl"),
    include_str!("shaders/haze.wgsl"),
    include_str!("shaders/sky_colour.wgsl"),
    include_str!("shaders/face.wgsl"),
    include_str!("shaders/morph.wgsl"),
    include_str!("shaders/cover.wgsl")
);

/// The atmosphere: how thick, and how fast it thins with height.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Haze {
    /// Extinction at `y = 0`, in blocks^-1.
    pub density: f32,
    /// Height over which the extinction falls by `e`, in blocks.
    pub scale_height: f32,
}

impl Default for Haze {
    fn default() -> Self {
        Self {
            density: 1.0 / 20_000.0,
            scale_height: 600.0,
        }
    }
}

impl Haze {
    /// Fraction of the haze colour covering `p` as seen from `eye`, `0..=1`.
    pub fn amount(&self, eye: glam::Vec3, p: glam::Vec3) -> f32 {
        let inv_h = 1.0 / self.scale_height;
        let d = p.distance(eye);
        let delta = (p.y - eye.y) * inv_h;
        let g = if delta.abs() < 1e-2 {
            1.0 - 0.5 * delta + delta * delta / 6.0
        } else {
            (1.0 - (-delta).clamp(-30.0, 30.0).exp()) / delta
        };
        let tau = self.density * d * (-eye.y * inv_h).clamp(-30.0, 30.0).exp() * g;
        1.0 - (-tau).exp()
    }

    /// The `FrameUniform::haze` packing: `[density, 1 / scale_height, 0, 0]`.
    pub fn uniform(&self) -> [f32; 4] {
        [self.density, 1.0 / self.scale_height, 0.0, 0.0]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::vec3;

    const GROUND: glam::Vec3 = vec3(8.0, 40.0, 8.0);

    #[test]
    fn zero_distance_is_clear_bounded_and_monotonic_along_a_ray() {
        let h = Haze::default();
        assert_eq!(h.amount(GROUND, GROUND), 0.0);
        for eye_y in [-500.0, 40.0, 3000.0] {
            for slope in [-0.5f32, 0.0, 0.3, 2.0] {
                let eye = vec3(0.0, eye_y, 0.0);
                let dir = vec3(1.0, slope, 0.0).normalize();
                let mut prev = 0.0;
                for i in 0..200 {
                    let a = h.amount(eye, eye + dir * (i as f32 * 1500.0));
                    assert!((0.0..=1.0).contains(&a), "{a} out of range");
                    assert!(a >= prev - 1e-6, "{a} < {prev}: not monotonic");
                    prev = a;
                }
            }
        }
    }

    #[test]
    fn it_is_continuous_through_the_horizontal_and_finite_everywhere() {
        let h = Haze::default();
        let eye = vec3(0.0, 0.0, 0.0);
        // About one optical depth, where haze is most sensitive to g.
        let d = 1.0 / h.density;
        let rise = |delta: f32| delta * h.scale_height;
        let flat = h.amount(eye, eye + vec3(d, 0.0, 0.0));
        let almost = h.amount(eye, eye + vec3(d, rise(1e-6), 0.0));
        assert!((almost - flat).abs() < 1e-5, "{almost} vs {flat}");
        // Both sides of the series threshold (delta = 1e-2).
        let below = h.amount(eye, eye + vec3(d, rise(0.9998e-2), 0.0));
        let above = h.amount(eye, eye + vec3(d, rise(1.0002e-2), 0.0));
        assert!((above - below).abs() < 2e-6, "{above} vs {below}");

        for ey in [-1e6f32, 0.0, 1e7] {
            for py in [-1e6f32, 0.0, 1e7] {
                for d in [0.0f32, 1e9] {
                    let a = h.amount(vec3(0.0, ey, 0.0), vec3(d, py, 0.0));
                    assert!(
                        a.is_finite() && (0.0..=1.0).contains(&a),
                        "{ey} {py} {d}: {a}"
                    );
                }
            }
        }
    }

    #[test]
    fn the_near_world_stays_clear() {
        let a = Haze::default().amount(GROUND, GROUND + vec3(1024.0, 0.0, 0.0));
        assert!(a < 0.05, "{a} at 1024 blocks");
    }

    #[test]
    fn it_is_an_atmosphere_not_a_wall() {
        let a = Haze::default().amount(GROUND, GROUND + vec3(50_000.0, 0.0, 0.0));
        assert!((0.5..0.95).contains(&a), "{a} at 50 km");
    }

    #[test]
    fn higher_sees_farther() {
        let h = Haze::default();
        let far = vec3(100_000.0, 0.0, 0.0);
        let low = h.amount(vec3(0.0, 40.0, 0.0), vec3(0.0, 40.0, 0.0) + far);
        let high = h.amount(vec3(0.0, 3000.0, 0.0), vec3(0.0, 3000.0, 0.0) + far);
        assert!(high < low, "{high} !< {low}");
    }

    #[test]
    fn the_distance_is_the_straight_line_not_the_horizontal_one() {
        // Straight down 20 km: no horizontal travel at all, through air that
        // thickens by e^10 over the way.
        let a = Haze::default().amount(GROUND, GROUND - vec3(0.0, 20_000.0, 0.0));
        assert!(a > 0.99, "{a}");
    }

    #[test]
    fn the_uniform_packs_density_and_inverse_scale_height() {
        let u = Haze::default().uniform();
        assert_eq!(u, [1.0 / 20_000.0, 1.0 / 600.0, 0.0, 0.0]);
    }

    /// The dissolve's shader is `mesh.wgsl` with its entry points renamed
    /// and the cover added: every edit found its line (it panics if not),
    /// and what is left has one vertex and one fragment entry point, the
    /// dissolve's own.
    #[test]
    fn the_dissolve_shader_is_mesh_wgsl_with_its_five_edits() {
        let source = dissolve_wgsl();
        for once in [
            "@vertex",
            "@fragment",
            "fn vs_main(",
            "fn fs_main(",
            "fn mesh_vertex(",
            "fn mesh_colour(",
            "@interpolate(flat) cover: vec2<f32>,",
        ] {
            assert_eq!(source.matches(once).count(), 1, "`{once}`");
        }
        assert!(source.contains("var out = mesh_vertex(in);"));
        assert!(source.contains("let color = mesh_colour(in);"));
        // And the frame's own shader is untouched by any of it.
        assert!(!MESH_WGSL.contains("node_covers"));
    }

    /// The lamp's shader is `mesh.wgsl` with the lamp's light added at a
    /// corner: the edit found its line (it panics if not), the entry points are
    /// `mesh.wgsl`'s own, nothing more is handed to the pixel, and the frame's
    /// own shader knows of no lamp.
    #[test]
    fn the_lamp_shader_is_mesh_wgsl_with_its_one_edit() {
        let source = lamp_wgsl();
        for once in [
            "@vertex",
            "@fragment",
            "fn vs_main(",
            "fn fs_main(",
            "out.light = seen_light(sky, block_light(face)) * lit_ao\n        + lamp_colour(in.packed1",
            "fn lamp_light(",
            "const LAMP_COLOUR: vec3<f32>",
        ] {
            assert_eq!(source.matches(once).count(), 1, "`{once}`");
        }
        assert_eq!(
            source.matches("@location(").count(),
            MESH_WGSL.matches("@location(").count(),
            "the pixel is handed more than without a lamp"
        );
        for word in ["lamp_light", "lamp_colour", "LAMP_COLOUR"] {
            assert!(!MESH_WGSL.contains(word), "mesh.wgsl knows of `{word}`");
        }
    }

    /// A lamp has the colour of fire, what it lights is half as bright again as
    /// noon on level ground, and its flame as bright as noon (`docs/LIGHT.md`
    /// §6.4): any brighter, and the flame burns out to yellow.
    #[test]
    fn a_lamp_lights_in_the_colour_of_fire_and_its_flame_is_as_bright_as_noon() {
        let source = lamp_wgsl();
        let noon = crate::aggregate::face_light(glam::Vec3::Y, &crate::Sky::at(0.5));
        let bright = |c: glam::Vec3| c.dot(glam::vec3(0.2126, 0.7152, 0.0722));
        // How many times as bright as noon.
        let of_noon = |name: &str| {
            let from = source.split_once(&format!("const {name}: vec3<f32> = vec3<f32>("));
            let (numbers, _) = from.and_then(|c| c.1.split_once(')')).expect("a colour");
            let numbers = numbers.split(',').map(|n| n.trim().parse::<f32>());
            let numbers: Vec<f32> = numbers.collect::<Result<_, _>>().expect("numbers");
            let [r, g, b] = numbers[..] else {
                panic!("{name}: {numbers:?} is no colour");
            };
            assert!(
                r > g && g > b,
                "{name}: {numbers:?} is not the colour of fire"
            );
            bright(glam::vec3(r, g, b)) / bright(noon)
        };
        let (lit, flame) = (of_noon("LAMP_COLOUR"), of_noon("FLAME_COLOUR"));
        assert!((1.4..1.6).contains(&lit), "{lit} times noon's light");
        assert!(
            (0.93..1.07).contains(&flame),
            "a flame of {flame} times noon's"
        );
    }
}
