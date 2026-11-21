//! Where the far terrain's triangles are: what `--bench gate` draws at its
//! three eyes, at every far quality and at a range of quad sizes, counted by
//! what the GPU is handed (patches, triangles, indices, vertices), by what a
//! triangle is (a top, a wall, a wall on a patch's edge), by distance, by how
//! tall it stands on screen, and by what becomes of it -- and what the same
//! view cost while the far terrain was a smooth surface (issue #422).
//!
//! Measurement, not a check. The M3 is GPU-bound on the vertices it shades
//! for the far terrain (`docs/PHASE3_ARCHITECTURE.md` §9.8), and the first
//! lever is knowing how many there are. Everything here is the game's own:
//! `far_view`, the bench's eyes, camera path and hole, `CameraUniform`'s
//! projection, the renderer's `Frustum`, and the renderer's own functions
//! for which triangles a patch is drawn with for an eye (`ListFor`) and
//! where a corner ends up (`patch_positions`) -- so the patch count it prints
//! is the bench's `far terrain drawn` line, and can be checked against it.
//!
//! ```bash
//! cargo test --release -p cubara --bin cubara far_census -- --ignored --nocapture
//! ```

use std::collections::BTreeMap;

use cubara_render::far::{
    dense_patch, distinct_vertices, hidden_height, lowest_over, patch_positions,
    shaded_with_cache, ListFor, PatchShape, FAR_CELL_VERTICES,
};
use cubara_render::{Aabb, CameraUniform, Frustum};
use cubara_voxel::ChunkCoord;
use cubara_world::far::{self, PatchHeights, PATCH_QUADS};
use cubara_world::{node, World, WorldGen};
use glam::{Vec3, Vec4};

use crate::bench::{GateEye, GATE_EYES};
use crate::far_streaming::{far_view_scaled, to_far_faces, FarQuality, FAR_QUAD_SCALE};

const SIZE: (u32, u32) = (1920, 1080);

/// Camera directions sampled along the path the bench measures: frame
/// 200 to 2,200 at 1/240 virtual s a frame, a yaw of 0.3 rad per virtual s.
const YAWS: usize = 40;

/// The triangles one patch was drawn with while the far terrain was a smooth
/// surface: a 35 x 35 grid of vertices -- its 33 x 33 heights and the skirt
/// ring -- two triangles a cell, every patch alike.
const SMOOTH_TRIANGLES: f64 = 34.0 * 34.0 * 2.0;

/// What a triangle is part of.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Part {
    Top,
    Wall,
    /// A wall on a patch's edge: the step to the neighbouring patch, and
    /// the skirt under it.
    EdgeWall,
}

/// Triangles in one class, split by what becomes of them.
#[derive(Clone, Copy, Default)]
struct Row {
    total: f64,
    front: f64,
    back: f64,
    /// Seen exactly edge-on ([`Fate::EdgeOn`]).
    edge_on: f64,
    /// Wholly outside one plane of the view: clipped away.
    off_screen: f64,
    /// No area: a face the join folded flat or cut off at the box's floor.
    zero_area: f64,
    /// A corner moved by the join to the voxels' box
    /// (`cubara_render::far::place`).
    in_hole: f64,
}

impl Row {
    fn add(&mut self, t: &Triangle) {
        self.total += 1.0;
        match t.fate {
            Fate::Front => self.front += 1.0,
            Fate::Back => self.back += 1.0,
            Fate::EdgeOn => self.edge_on += 1.0,
            Fate::OffScreen => self.off_screen += 1.0,
            Fate::ZeroArea => self.zero_area += 1.0,
        }
        if t.in_hole {
            self.in_hole += 1.0;
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Fate {
    Front,
    Back,
    /// Its plane passes through the eye: neither side is shown, and on
    /// screen it is a line with no area. The gate eyes stand on whole blocks
    /// and every face plane is on a whole block, so this is not rare here: a
    /// top at the eye's own height, a wall on the eye's own x or z.
    EdgeOn,
    OffScreen,
    ZeroArea,
}

struct Triangle {
    fate: Fate,
    in_hole: bool,
    /// From the eye to its centroid, in blocks.
    distance: f32,
    /// Its height on screen, in pixels; `None` when a corner is behind the
    /// eye.
    face_px: Option<f32>,
    part: Part,
}

#[derive(Default)]
struct Census {
    frames: f64,
    /// Patches in view: one draw each.
    patches: f64,
    /// Triangles of the patches in view with every wall, whichever way it
    /// looks: what would be drawn without the direction culling.
    every_wall: f64,
    /// Indices issued: three a triangle drawn.
    indices: f64,
    /// Vertices the draws name, each once a draw.
    vertices: f64,
    /// Vertices a GPU that remembers only the last 32 it shaded would shade
    /// (`cubara_render::far::shaded_with_cache`).
    shaded: f64,
    all: Row,
    by_octave: BTreeMap<i32, Row>,
    by_height: BTreeMap<i32, Row>,
    by_part: BTreeMap<Part, Row>,
    /// Triangles in front of the eye whose facing by their normal and by
    /// their winding on screen disagree -- the check on the facing columns.
    facing_disagrees: f64,
    facing_checked: f64,
}

/// Height buckets: `[2^(k-1), 2^k)` pixels, `k` from -2 (under 1/4 px) to 6
/// (32 px and up); `i32::MAX` for a face with a corner behind the eye.
fn height_bucket(px: Option<f32>) -> i32 {
    match px {
        None => i32::MAX,
        Some(px) => (px.max(1e-6).log2().floor() as i32 + 1).clamp(-2, 6),
    }
}

fn height_label(k: i32) -> String {
    let px = |e: i32| {
        let v = 2f32.powi(e);
        if v < 1.0 {
            format!("{v}")
        } else {
            format!("{v:.0}")
        }
    };
    match k {
        i32::MAX => "a corner behind the eye".to_string(),
        -2 => format!("< {} px", px(-2)),
        6 => format!(">= {} px", px(5)),
        k => format!("{}-{} px", px(k - 1), px(k)),
    }
}

/// `[2^k, 2^(k+1))` blocks, in thousands of 1,024.
fn octave_label(k: i32) -> String {
    let kb = |e: i32| format!("{}", 2f64.powi(e - 10));
    format!("{}-{}k", kb(k), kb(k + 1))
}

/// One patch as the renderer draws it for the census's eye: its triangles
/// (`ListFor`), and what they cost to issue.
struct Drawn {
    indices: Vec<u16>,
    /// Triangles it would be with every wall.
    every_wall: usize,
    vertices: u32,
    shaded: u64,
    /// Where each vertex is, and where it would be with no voxels' box.
    at: Vec<Vec3>,
    unjoined: Vec<Vec3>,
}

/// The fate of each triangle of `drawn`, seen through `view_proj` from `eye`.
fn triangles(
    drawn: &Drawn,
    view_proj: glam::Mat4,
    eye: Vec3,
    census: &mut Census,
    mut emit: impl FnMut(Triangle),
) {
    let outside_one_plane = |c: [Vec4; 3]| {
        let all = |f: &dyn Fn(Vec4) -> bool| c.iter().all(|&v| f(v));
        all(&|v| v.x > v.w)
            || all(&|v| v.x < -v.w)
            || all(&|v| v.y > v.w)
            || all(&|v| v.y < -v.w)
            || all(&|v| v.z > v.w)
            || all(&|v| v.z < 0.0)
    };
    for t in drawn.indices.chunks(3) {
        let [i0, i1, i2] = [t[0] as usize, t[1] as usize, t[2] as usize];
        let (p0, p1, p2) = (drawn.at[i0], drawn.at[i1], drawn.at[i2]);
        let clip = [p0, p1, p2].map(|p| view_proj * Vec4::new(p.x, p.y, p.z, 1.0));
        // How tall the triangle stands on screen.
        let face_px = clip.iter().all(|c| c.w > 0.0).then(|| {
            let ys = clip.map(|c| c.y / c.w * SIZE.1 as f32 / 2.0);
            let (lo, hi) = ys
                .iter()
                .fold((f32::MAX, f32::MIN), |(l, h), &y| (l.min(y), h.max(y)));
            hi - lo
        });
        // A top is three corners of one quad; a wall on a patch's edge has
        // a vertex under the edge.
        let part = if t.iter().any(|&v| v as usize >= FAR_CELL_VERTICES) {
            Part::EdgeWall
        } else if t.iter().all(|&v| v / 4 == t[0] / 4) {
            Part::Top
        } else {
            Part::Wall
        };
        // In f64, where it is exact: the corners are whole blocks
        // (`place`), and so are the gate eyes.
        let [d0, d1, d2] = [p0, p1, p2].map(|p| p.as_dvec3());
        let normal = (d1 - d0).cross(d2 - d0);
        let facing = normal.dot(eye.as_dvec3() - d0);
        let fate = if normal.length_squared() == 0.0 {
            Fate::ZeroArea
        } else if outside_one_plane(clip) {
            Fate::OffScreen
        } else if facing == 0.0 {
            Fate::EdgeOn
        } else if facing > 0.0 {
            Fate::Front
        } else {
            Fate::Back
        };
        // The same facing from the winding on screen: counter-clockwise is
        // front (wgpu's default `FrontFace::Ccw`, which the far pipeline
        // keeps). In f64 as well, so that what is checked is the rule and
        // not `f32`'s rounding of a sliver's area. An edge-on triangle has
        // no winding to check: its area on screen is rounding noise of
        // either sign (measured at the ground eye: 40% of them positive).
        if matches!(fate, Fate::Front | Fate::Back) && clip.iter().all(|c| c.w > 0.0) {
            let m = view_proj.as_dmat4();
            let s = [d0, d1, d2].map(|p| {
                let c = m * p.extend(1.0);
                glam::DVec2::new(c.x, c.y) / c.w
            });
            let area = (s[1] - s[0]).perp_dot(s[2] - s[0]);
            census.facing_checked += 1.0;
            if (area > 0.0) != (fate == Fate::Front) {
                census.facing_disagrees += 1.0;
            }
        }
        emit(Triangle {
            fate,
            in_hole: [i0, i1, i2].iter().any(|&v| drawn.at[v] != drawn.unjoined[v]),
            distance: ((p0 + p1 + p2) / 3.0 - eye).length(),
            face_px,
            part,
        });
    }
}

/// The far terrain's selection for `gate_eye` at `quality`, with every quad,
/// error bound and floor `coarser` times as wide on screen as the quality
/// names them (1: the sizes the smooth surface was drawn at; the game draws
/// at `far_streaming::FAR_QUAD_SCALE`).
fn select_at(
    gen: &WorldGen,
    gate_eye: &GateEye,
    quality: FarQuality,
    coarser: f64,
) -> (far::Hole, Vec<PatchHeights>) {
    let eye = gate_eye.eye;
    let schedule = node::schedule_for_radius(crate::streaming::render_radius_chunks());
    let (min, max) = node::covered_box_3d(ChunkCoord::from_world_pos(eye), &schedule);
    let hole = far::Hole {
        min: min.map(|c| (c * 16) as f64),
        max: max.map(|c| (c * 16) as f64),
    };
    let view = far_view_scaled(eye.map(f64::from), SIZE.1, Some(hole), quality, coarser)
        .expect("a quality that draws the far terrain");
    (hole, far::build(gen, &view))
}

/// What the far terrain costs from `gate_eye`, over the bench's camera path.
/// `detail`: also every triangle's fate, which is most of the time.
fn census_of(
    gate_eye: &GateEye,
    hole: far::Hole,
    patches: &[PatchHeights],
    detail: bool,
) -> Census {
    let eye = gate_eye.eye;
    let eye_v = Vec3::from(eye);
    // The renderer's view of them: its quads, its boxes and its hole
    // (`to_far_params`), in f32.
    let placement = |p: &PatchHeights| {
        let [ox, oz] = p.key.origin();
        (
            [ox as f32, oz as f32],
            p.key.quad() as f32,
            p.skirt_blocks() as f32,
        )
    };
    let shapes: Vec<PatchShape> = patches
        .iter()
        .map(|p| PatchShape::of(&dense_patch(&to_far_faces(p)), p.skirt_blocks() as f32))
        .collect();
    let boxes: Vec<Aabb> = patches
        .iter()
        .zip(&shapes)
        .map(|(p, shape)| {
            let (origin, quad, _) = placement(p);
            let (lo, hi) = shape.min_max();
            let size = quad * PATCH_QUADS as f32;
            Aabb {
                min: Vec3::new(origin[0], lo, origin[1]),
                max: Vec3::new(origin[0] + size, hi, origin[1] + size),
            }
        })
        .collect();
    let hole_box = Aabb {
        min: Vec3::from(hole.min.map(|v| v as f32)),
        max: Vec3::from(hole.max.map(|v| v as f32)),
    };
    let in_hole = |b: &Aabb| hole_box.min.cmple(b.min).all() && b.max.cmple(hole_box.max).all();
    // Where the hidden vertices go, as `FarTerrain::prepare` works it out.
    let held: Vec<Option<Aabb>> = boxes.iter().copied().map(Some).collect();
    let hidden = hidden_height(
        hole_box.min,
        hole_box.max,
        eye_v,
        lowest_over(&held, &hole_box),
    );
    let raised = hidden > hole_box.max.y;
    // Each patch's triangles for this eye: the eye stands still, so they
    // are the same in every direction it looks.
    let drawn: Vec<Drawn> = patches
        .iter()
        .zip(&shapes)
        .zip(&boxes)
        .map(|((p, shape), b)| {
            let (_, quad, _) = placement(p);
            let made_for = ListFor::of(b, Some(&hole_box), raised, eye_v, 0.0);
            let mut indices = Vec::new();
            made_for.indices(shape, quad, &mut indices);
            let every = ListFor {
                facing: [true; 4],
                ..made_for
            };
            let mut all = Vec::new();
            every.indices(shape, quad, &mut all);
            let hole = (hole_box.min, hole_box.max);
            Drawn {
                every_wall: all.len() / 3,
                vertices: distinct_vertices(&indices),
                shaded: shaded_with_cache(&indices, 32),
                at: patch_positions(shape, placement(p), Some(hole), hidden),
                unjoined: patch_positions(shape, placement(p), None, 0.0),
                indices,
            }
        })
        .collect();

    let aspect = SIZE.0 as f32 / SIZE.1 as f32;
    let mut census = Census::default();
    for s in 0..YAWS {
        let frame = 200.0 + (s as f32 + 0.5) * 2000.0 / YAWS as f32;
        let yaw = frame / 240.0 * 0.3;
        let dir = glam::vec3(yaw.cos(), -0.25, yaw.sin());
        let view_proj = CameraUniform::look_view_proj(aspect, eye_v, dir);
        let frustum = Frustum::from_view_proj(view_proj);
        census.frames += 1.0;
        for (i, drawn) in drawn.iter().enumerate() {
            if !frustum.intersects_aabb(&boxes[i]) || in_hole(&boxes[i]) {
                continue;
            }
            census.patches += 1.0;
            census.every_wall += drawn.every_wall as f64;
            census.indices += drawn.indices.len() as f64;
            census.vertices += drawn.vertices as f64;
            census.shaded += drawn.shaded as f64;
            if !detail {
                census.all.total += (drawn.indices.len() / 3) as f64;
                continue;
            }
            let mut tris = Vec::with_capacity(drawn.indices.len() / 3);
            triangles(drawn, view_proj, eye_v, &mut census, |t| tris.push(t));
            for t in &tris {
                census.all.add(t);
                let octave = t.distance.max(1.0).log2().floor() as i32;
                census.by_octave.entry(octave).or_default().add(t);
                census
                    .by_height
                    .entry(height_bucket(t.face_px))
                    .or_default()
                    .add(t);
                census.by_part.entry(t.part).or_default().add(t);
            }
        }
    }
    census
}

/// `v` a frame, with thousands separated.
fn per_frame(v: f64, frames: f64) -> String {
    let s = ((v / frames).round() as u64).to_string();
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

fn print_table(title: &str, rows: &[(String, Row)], frames: f64, all: f64) {
    let pct = |v: f64, of: f64| {
        if of > 0.0 {
            format!("{:.0}%", 100.0 * v / of)
        } else {
            "-".to_string()
        }
    };
    println!();
    println!("| {title} | triangles | share | front | back | edge-on | off screen | zero area | moved by the join |");
    println!("|---|--:|--:|--:|--:|--:|--:|--:|--:|");
    for (label, r) in rows {
        println!(
            "| {label} | {} | {} | {} | {} | {} | {} | {} | {} |",
            per_frame(r.total, frames),
            pct(r.total, all),
            pct(r.front, r.total),
            pct(r.back, r.total),
            pct(r.edge_on, r.total),
            pct(r.off_screen, r.total),
            pct(r.zero_area, r.total),
            pct(r.in_hole, r.total),
        );
    }
}

/// The quad sizes the tables below are counted at: the quality's own, the
/// game's, and what lies between and beyond.
const SCALES: [f64; 7] = [1.0, 1.25, 1.4, 1.5, 2.0, 2.5, 3.0];

/// The table issue #422 is judged by: at every gate eye, at Medium and High
/// and at every quad size, what the far terrain costs to issue as blocks --
/// and what the same patches cost as the smooth surface they replaced.
#[test]
#[ignore]
fn far_census() {
    let gen = WorldGen::new(World::new().seed());
    println!(
        "{}x{}, 60 deg vertical; {YAWS} directions along the bench's path; the game draws at \
         x{FAR_QUAD_SCALE}.",
        SIZE.0, SIZE.1
    );
    println!();
    println!(
        "| eye | quality | quads | patches held | in view (= draws) | smooth triangles | \
         triangles, every wall | triangles drawn | indices | vertices named | vertices shaded, \
         a cache of 32 |"
    );
    println!("|---|---|---|--:|--:|--:|--:|--:|--:|--:|--:|");
    for gate_eye in &GATE_EYES {
        for quality in [FarQuality::Medium, FarQuality::High] {
            for scale in SCALES {
                let (hole, patches) = select_at(&gen, gate_eye, quality, scale);
                let c = census_of(gate_eye, hole, &patches, false);
                println!(
                    "| {} | {} | x{scale} | {} | {} | {} | {} | {} | {} | {} | {} |",
                    gate_eye.name,
                    quality.name(),
                    patches.len(),
                    per_frame(c.patches, c.frames),
                    per_frame(c.patches * SMOOTH_TRIANGLES, c.frames),
                    per_frame(c.every_wall, c.frames),
                    per_frame(c.all.total, c.frames),
                    per_frame(c.indices, c.frames),
                    per_frame(c.vertices, c.frames),
                    per_frame(c.shaded, c.frames),
                );
            }
        }
    }
}

/// Where High's triangles are at each gate eye, at the game's quad size: by
/// what they are, by distance and by size on screen, and what becomes of
/// each.
#[test]
#[ignore]
fn far_census_detail() {
    let gen = WorldGen::new(World::new().seed());
    for gate_eye in &GATE_EYES {
        let (hole, patches) = select_at(&gen, gate_eye, FarQuality::High, FAR_QUAD_SCALE);
        let c = census_of(gate_eye, hole, &patches, true);
        let frames = c.frames;
        println!();
        println!(
            "### Gate eye {} {:?}: {} patches, {} triangles a frame",
            gate_eye.name,
            gate_eye.eye,
            per_frame(c.patches, frames),
            per_frame(c.all.total, frames),
        );
        println!(
            "High at {}x{}, quads x{FAR_QUAD_SCALE}, 60 deg vertical; {YAWS} directions along \
             the bench's path; hole {:?}..{:?}; facing checked on screen for {:.0} triangles a \
             frame, {:.0} disagree; {:.0} a frame are seen exactly edge-on",
            SIZE.0,
            SIZE.1,
            hole.min,
            hole.max,
            c.facing_checked / frames,
            c.facing_disagrees / frames,
            c.all.edge_on / frames,
        );
        // The facing columns rest on this, and it is exact: a corner is on
        // whole blocks and so is a gate eye, so a triangle is in front of
        // the eye, behind it, or exactly edge-on -- which is its own column,
        // because an edge-on triangle has no winding. Until that column
        // existed this check allowed one disagreement in a thousand and the
        // ground eye had 3.7: every one of them a top at the eye's own
        // height or a wall on the eye's own x or z, counted as facing away
        // while its area on screen was rounding noise of either sign.
        assert_eq!(
            c.facing_disagrees, 0.0,
            "normal and winding disagree on {} of {} triangles",
            c.facing_disagrees, c.facing_checked
        );
        let all = c.all.total;
        let total = [("all".to_string(), c.all)];
        print_table("", &total, frames, all);
        let rows: Vec<_> = c
            .by_part
            .iter()
            .map(|(&k, &r)| (format!("{k:?}"), r))
            .collect();
        print_table("part", &rows, frames, all);
        let rows: Vec<_> = c
            .by_octave
            .iter()
            .map(|(&k, &r)| (octave_label(k), r))
            .collect();
        print_table("distance, blocks", &rows, frames, all);
        let rows: Vec<_> = c
            .by_height
            .iter()
            .map(|(&k, &r)| (height_label(k), r))
            .collect();
        print_table("triangle height on screen", &rows, frames, all);
    }
}
