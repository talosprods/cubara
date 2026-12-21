//! **The owner's mountain, in pixels, from near and from afar** (issue #423,
//! done-when item 3; the owner's play-test of 2026-11-14: "from afar it is
//! mostly stone; right in front of it, much more grass").
//!
//! The consistency harness (`crates/render/tests/lod_consistency`) holds
//! every level's faces to level 0's over the same ground, face area by face
//! area. This is the same claim as the owner saw it -- what share of a
//! mountain's pixels is stone -- in the game's own selection and meshes:
//!
//! - **The mountain**: the default seed's highest column, [`PEAK`] (the
//!   owner's mountain of `docs/PHASE3_ARCHITECTURE.md` §9.3), and the ground
//!   within [`MASSIF`] blocks of it, sideways. Only pixels that show that
//!   ground are counted.
//! - **The eyes**: on one line of sight through the peak, from [`APPROACH`],
//!   pitched [`PITCH_DEG`] down, at [`DISTANCES`] blocks -- one per voxel
//!   level at the peak, 0 to 3. Each frame is the game's 60-degree frame
//!   cropped to the nearest one's framing and enlarged: the field of view
//!   narrows as the distance grows, so every frame shows the same ground at
//!   the same size (the lead's zoom pairs).
//! - **What is drawn**: the nodes the game selects around each eye
//!   (`desired_nodes_3d` at `VERTICAL_LOD_SQUASH`, the default schedule),
//!   generated and meshed by the game's mesher as built (no distance morph),
//!   without trees, rasterised into the tests' software depth buffer
//!   ([`Raster`]). A pixel is the material of the face it shows, by the
//!   face's texture: stone, soil, or the surface block's (grass, top and
//!   side). Only nodes that can stand in front of the mountain or on it are
//!   drawn: a node farther from the eye, sideways, than the mountain's far
//!   edge can hide none of it.
//! - **The reference**: level 0 over the same ground, **from the same eye**,
//!   in the same frame. So the difference is the level of detail's alone;
//!   the near frame against the far one is reported beside it, and holds
//!   the perspective's difference as well.
//!
//! No GPU; seconds in `cargo test`. The full table:
//!
//! ```text
//! cargo test -p cubara mountain_pixels_report -- --ignored --nocapture
//! ```

use cubara_voxel::{BlockRegistry, ChunkCoord, Face};
use cubara_world::mesh::mesh_node_with;
use cubara_world::node::{desired_nodes_3d, NodeKey, DEFAULT_RING_SCHEDULE};
use cubara_world::{GroundLayer, TerrainBlocks, World, WorldGen, WorldSnapshot};
use glam::{DMat4, DVec3, DVec4};

use crate::far_census::Raster;
use crate::streaming::VERTICAL_LOD_SQUASH;

/// What a pixel shows, by the texture of its face.
const STONE: usize = 0;
const SOIL: usize = 1;
/// The surface block: grass, its top and its side.
const SURFACE: usize = 2;
/// Anything else (an ore, a tree's block): counted, and in no share.
const OTHER: usize = 3;
const CLASSES: [&str; 4] = ["stone", "soil", "surface", "other"];

/// The owner's mountain: the default seed's highest column within 128
/// blocks of its peak at about (-3072, -3232) (`far_study.rs`'s
/// `ZOOM_PEAK`), and its top. Held to the world by
/// [`the_peak_is_the_highest_column_around`].
const PEAK: [i32; 3] = [-3069, 239, -3236];

/// The side the eyes stand on, sideways from the peak: the approach whose
/// line of sight clears the ground most at every pitch from 8 to 20
/// degrees (22 to 24 blocks at 750 blocks out, from the height field;
/// **chosen** on that, not derived).
const APPROACH: [f64; 2] = [-1.0, -1.0];

/// How far the line of sight dips toward the peak. **Chosen, not derived**:
/// a flier's look, which sees the mountain's face and not only its outline.
const PITCH_DEG: f64 = 12.0;

/// The eyes, sideways from the peak in blocks, and the level of detail the
/// game draws the peak at from there (rings of 160, 288, 512 and 1,024
/// blocks: `DEFAULT_RING_SCHEDULE`). **Chosen**: each well inside its ring.
const DISTANCES: [(u32, f64); 4] = [(0, 100.0), (1, 220.0), (2, 400.0), (3, 750.0)];

/// The ground counted: within this many blocks of the peak, sideways.
/// **Chosen, not derived**: the summit massif, nearer to the peak than the
/// nearest eye is.
const MASSIF: f64 = 80.0;

/// The frame, in pixels: a third of 1920 x 1080 to a side.
const SIZE: (usize, usize) = (640, 360);

/// The nearest frame's vertical field of view, the game's (`CameraUniform`).
const FOV_NEAR_DEG: f64 = 60.0;

/// Per level, the most its stone share of the mountain's pixels may differ
/// from level 0's seen from the same eye, in points. **Chosen, not
/// derived**: just over the worst measured on the M3 with the default top
/// rule -- 0.6, 2.4 and 4.3 points at levels 1, 2 and 3, **each one less
/// stone than level 0**, not more (`docs/PHASE3_ARCHITECTURE.md` §9.14).
/// Under main's material rule before #432 levels 2 and 3 are 23 and 40
/// points *over* ([`the_mountain_pixels_see_the_old_material_rule`]).
const STONE_POINTS: [f64; 4] = [0.5, 1.0, 3.0, 5.0];

/// The most the stone share seen from afar may differ from the stone share
/// seen up close, in points -- the owner's own comparison, which holds the
/// perspective's difference besides the level's. **Chosen, not derived**,
/// just over the worst measured (4.9 points, level 3: 1.5% against 6.4%).
const NEAR_FAR_POINTS: f64 = 5.5;

/// The least share of the mountain's pixels level 0 must show as stone from
/// every eye: the count has to see stone where the ground has it, or every
/// bound above holds of nothing. **Chosen, not derived**: half the 5.8 to
/// 6.4% measured.
const LEVEL_0_STONE: f64 = 0.03;

/// One eye and its frame.
#[derive(Clone, Copy, Debug)]
struct Pose {
    eye: DVec3,
    look: DVec3,
    /// Vertical field of view, radians.
    fov_y: f64,
}

impl Pose {
    /// The eye `distance` blocks out from [`PEAK`], sideways, on the line of
    /// sight of [`APPROACH`] and [`PITCH_DEG`], framed as the nearest eye
    /// frames the peak.
    fn at(distance: f64) -> Self {
        let peak = DVec3::new(
            PEAK[0] as f64 + 0.5,
            PEAK[1] as f64 + 1.0,
            PEAK[2] as f64 + 0.5,
        );
        let side = DVec3::new(APPROACH[0], 0.0, APPROACH[1]).normalize();
        let rise = PITCH_DEG.to_radians().tan();
        let eye = peak + side * distance + DVec3::Y * distance * rise;
        let near = DISTANCES[0].1;
        let half = (FOV_NEAR_DEG.to_radians() / 2.0).tan() * near / distance;
        Self {
            eye,
            look: (peak - eye).normalize(),
            fov_y: 2.0 * half.atan(),
        }
    }

    fn view(&self) -> DMat4 {
        DMat4::look_at_rh(self.eye, self.eye + self.look, DVec3::Y)
    }

    fn view_proj(&self) -> DMat4 {
        let aspect = SIZE.0 as f64 / SIZE.1 as f64;
        DMat4::perspective_rh(self.fov_y, aspect, 0.1, 10_000.0) * self.view()
    }

    /// The world point a pixel shows, from its depth (`1 / w`).
    fn point(&self, px: usize, py: usize, inv_w: f64) -> DVec3 {
        let aspect = SIZE.0 as f64 / SIZE.1 as f64;
        let tan = (self.fov_y / 2.0).tan();
        let w = 1.0 / inv_w;
        let ndc_x = (px as f64 + 0.5) / SIZE.0 as f64 * 2.0 - 1.0;
        let ndc_y = 1.0 - (py as f64 + 0.5) / SIZE.1 as f64 * 2.0;
        let in_view = DVec4::new(ndc_x * w * tan * aspect, ndc_y * w * tan, -w, 1.0);
        (self.view().inverse() * in_view).truncate()
    }

    /// How far the mountain's far edge is from the eye, sideways: nothing
    /// beyond it can stand in front of the mountain.
    fn reach(&self) -> f64 {
        let peak = DVec3::new(PEAK[0] as f64, 0.0, PEAK[2] as f64);
        let eye = DVec3::new(self.eye.x, 0.0, self.eye.z);
        eye.distance(peak) + MASSIF + 2.0
    }
}

/// What draws the mountain.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Drawn {
    /// The nodes the game selects around the eye.
    Game,
    /// Every node at one level, wherever it is.
    Level(u32),
}

/// The world, its registry and the texture -> material table, loaded once
/// per test.
struct Scene {
    snapshot: WorldSnapshot,
    gen: WorldGen,
    registry: BlockRegistry,
    blocks: TerrainBlocks,
    /// The texture names, in the layer order the meshes are made with.
    textures: Vec<String>,
}

impl Scene {
    fn new() -> Self {
        let registry = cubara_render::load_registry();
        let blocks = TerrainBlocks::from_registry(&registry);
        let world = World::over_test_land(cubara_world::DEFAULT_SEED);
        let textures = registry
            .texture_names()
            .into_iter()
            .map(str::to_string)
            .collect();
        Self {
            snapshot: world.snapshot(),
            gen: WorldGen::over_test_land(world.seed()),
            registry,
            blocks,
            textures,
        }
    }

    fn layer_of(&self, name: &str) -> u32 {
        self.textures
            .iter()
            .position(|t| t == name)
            .unwrap_or_else(|| panic!("no texture {name}")) as u32
    }

    fn class_of(&self, layer: u32) -> usize {
        match self.textures[layer as usize].as_str() {
            "stone" => STONE,
            "soil" => SOIL,
            "grass_top" | "grass_side" => SURFACE,
            _ => OTHER,
        }
    }

    /// The nodes that draw the mountain for `pose`: the game's selection or
    /// one level everywhere, kept where they can show or hide the mountain
    /// -- in the frame, within [`Pose::reach`] sideways, and in the band of
    /// rows that holds the ground (deep enough for a pit's floor).
    fn nodes(&self, pose: &Pose, drawn: Drawn) -> Vec<NodeKey> {
        let vp = pose.view_proj();
        let all = match drawn {
            Drawn::Game => {
                let at = pose.eye.as_vec3().to_array();
                desired_nodes_3d(
                    ChunkCoord::from_world_pos(at),
                    VERTICAL_LOD_SQUASH,
                    DEFAULT_RING_SCHEDULE,
                )
            }
            Drawn::Level(level) => {
                let size = 16 << level;
                let reach = pose.reach();
                let cells = |c: f64| {
                    ((c - reach) / size as f64).floor() as i32
                        ..=((c + reach) / size as f64).floor() as i32
                };
                let mut out = Vec::new();
                for nz in cells(pose.eye.z) {
                    for nx in cells(pose.eye.x) {
                        let (lo, hi) = self.ground_band(nx * size, nz * size, size);
                        for ny in lo.div_euclid(size)..=hi.div_euclid(size) {
                            out.push(NodeKey::new(level, [nx, ny, nz]));
                        }
                    }
                }
                out
            }
        };
        all.into_iter()
            .filter(|node| {
                let size = 16 << node.level;
                let o = node.world_origin();
                let (lo, hi) = self.ground_band(o[0], o[2], size);
                o[1] + size > lo
                    && o[1] <= hi
                    && within_reach(pose, o, size)
                    && in_frame(&vp, o, size)
            })
            .collect()
    }

    /// The rows a node column `size` blocks wide at `(x0, z0)` can show
    /// ground in: from under its lowest surface, by as deep as a pit goes
    /// (73 blocks on this seed, `pit_study.rs`), to over its highest.
    fn ground_band(&self, x0: i32, z0: i32, size: i32) -> (i32, i32) {
        let stride = (size / 16).max(1);
        let (mut lo, mut hi) = (i32::MAX, i32::MIN);
        for z in (z0..z0 + size).step_by(stride as usize) {
            for x in (x0..x0 + size).step_by(stride as usize) {
                let h = self.gen.surface_height(x, z);
                lo = lo.min(h);
                hi = hi.max(h);
            }
        }
        (lo - 80, hi + 16)
    }
}

/// Whether a node of `size` blocks at `origin` comes within [`Pose::reach`]
/// of the eye, sideways.
fn within_reach(pose: &Pose, origin: [i32; 3], size: i32) -> bool {
    let nearest = |e: f64, o: i32| e.clamp(o as f64, (o + size) as f64);
    let dx = pose.eye.x - nearest(pose.eye.x, origin[0]);
    let dz = pose.eye.z - nearest(pose.eye.z, origin[2]);
    (dx * dx + dz * dz).sqrt() <= pose.reach()
}

/// Whether a node's box can show in the frame: not wholly beyond one side
/// of it, nor behind the eye.
fn in_frame(vp: &DMat4, origin: [i32; 3], size: i32) -> bool {
    let corners: Vec<DVec4> = (0..8)
        .map(|k| {
            let c = DVec3::new(
                (origin[0] + size * (k & 1)) as f64,
                (origin[1] + size * ((k >> 1) & 1)) as f64,
                (origin[2] + size * ((k >> 2) & 1)) as f64,
            );
            *vp * c.extend(1.0)
        })
        .collect();
    let all = |f: &dyn Fn(&DVec4) -> bool| corners.iter().all(f);
    !(all(&|c| c.w < 0.05)
        || all(&|c| c.x > c.w)
        || all(&|c| c.x < -c.w)
        || all(&|c| c.y > c.w)
        || all(&|c| c.y < -c.w))
}

/// One triangle the frame was drawn from: what its face is.
#[derive(Clone, Copy, Debug)]
struct Quad {
    level: u32,
    class: usize,
    face: Face,
}

/// A frame of the mountain: who owns each pixel.
struct Frame {
    pose: Pose,
    raster: Raster,
    quads: Vec<Quad>,
}

/// Draw the mountain from `pose`, by `drawn`, with the game's generator and
/// mesher on every core.
fn draw(scene: &Scene, pose: Pose, drawn: Drawn) -> Frame {
    let mut nodes = scene.nodes(&pose, drawn);
    nodes.sort();
    let layer_of = |name: &str| scene.layer_of(name);
    let threads = crate::threads::hardware_threads().clamp(1, nodes.len().max(1));
    let next = std::sync::atomic::AtomicUsize::new(0);
    let mut meshes: Vec<(NodeKey, cubara_world::mesh::NodeGeometry)> = std::thread::scope(|s| {
        let workers: Vec<_> = (0..threads)
            .map(|_| {
                s.spawn(|| {
                    let mut mine = Vec::new();
                    loop {
                        let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some(&node) = nodes.get(i) else { break };
                        if let Some(g) = mesh_node_with(
                            &scene.snapshot,
                            &scene.registry,
                            &layer_of,
                            node,
                            scene.blocks,
                            false,
                        ) {
                            mine.push((node, g));
                        }
                    }
                    mine
                })
            })
            .collect();
        workers
            .into_iter()
            .flat_map(|w| w.join().expect("a meshing worker panicked"))
            .collect()
    });
    meshes.sort_by_key(|(node, _)| *node);

    let vp = pose.view_proj();
    let mut raster = Raster::new(SIZE.0, SIZE.1);
    let mut quads = Vec::new();
    for (node, g) in &meshes {
        let o = DVec3::new(g.origin[0] as f64, g.origin[1] as f64, g.origin[2] as f64);
        let at = |i: u32| {
            let v = g.mesh.vertices[i as usize];
            let p = o + DVec3::new(v.x() as f64, v.y() as f64, v.z() as f64);
            vp * p.extend(1.0)
        };
        // Triangle by triangle, as drawn: a coarse node's mesh is
        // watertight (`cubara_voxel::watertight`), a quad fanned with the
        // points on its edges, each piece what its quad is.
        for tri in g.mesh.indices.chunks(3) {
            let v = g.mesh.vertices[tri[0] as usize];
            let id = quads.len() as u32;
            quads.push(Quad {
                level: node.level,
                class: scene.class_of(v.tex_layer()),
                face: v.face(),
            });
            raster.draw([at(tri[0]), at(tri[1]), at(tri[2])], id);
        }
    }
    Frame {
        pose,
        raster,
        quads,
    }
}

/// What a frame shows of the mountain.
#[derive(Clone, Copy, Debug, Default)]
struct Shares {
    /// Pixels that show the mountain's ground.
    pixels: usize,
    /// Of those, per material class.
    class: [usize; 4],
    /// Of those, per level of detail.
    level: [usize; 4],
    /// Of the stone, how much is a top face (a pit's floor, mostly): the
    /// rest is sides (a pit's walls, a cave's mouth, a cliff).
    stone_tops: usize,
}

impl Shares {
    /// The share of the mountain's pixels of material `class`.
    fn share(&self, class: usize) -> f64 {
        self.class[class] as f64 / self.pixels.max(1) as f64
    }

    /// The level that draws most of it, and its share.
    fn mostly(&self) -> (u32, f64) {
        let (l, n) = self
            .level
            .iter()
            .enumerate()
            .max_by_key(|(_, n)| **n)
            .expect("four levels");
        (l as u32, *n as f64 / self.pixels.max(1) as f64)
    }
}

/// How a face of a coarse level is coloured, for the count.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Material {
    /// As the game made it: its texture.
    Game,
    /// **Main's rule before #432**, to see the measurement fail on it: a
    /// coarse top is the surface block, and a coarse side the layer at its
    /// own depth below its cell's top (`material_at` by the cell's surface,
    /// the `probe` of `4cd962d`). Level 0 keeps its own blocks.
    Old,
}

/// Count what a frame shows of the mountain.
fn count(scene: &Scene, frame: &Frame, material: Material) -> Shares {
    let mut out = Shares::default();
    let peak = (PEAK[0] as f64 + 0.5, PEAK[2] as f64 + 0.5);
    let mut tops = std::collections::HashMap::new();
    for py in 0..frame.raster.h {
        for px in 0..frame.raster.w {
            let at = py * frame.raster.w + px;
            let id = frame.raster.id[at];
            if id == u32::MAX {
                continue;
            }
            let p = frame.pose.point(px, py, frame.raster.depth[at]);
            if (p.x - peak.0).hypot(p.z - peak.1) > MASSIF {
                continue;
            }
            let quad = frame.quads[id as usize];
            let class = match material {
                Material::Old if quad.level > 0 => old_material(scene, &mut tops, quad, p),
                _ => quad.class,
            };
            out.pixels += 1;
            out.class[class] += 1;
            out.level[quad.level as usize] += 1;
            out.stone_tops += (class == STONE && quad.face == Face::PosY) as usize;
        }
    }
    out
}

/// Main's material rule before #432 ([`Material::Old`]) for a face of a
/// coarse level at `p`: the surface block on a top, the layer at the face's
/// depth below its cell's top on a side. The cell's top is today's
/// (`WorldGen::cell_top`), so only the material rule is main's.
fn old_material(
    scene: &Scene,
    tops: &mut std::collections::HashMap<(i32, i32, i32), i32>,
    quad: Quad,
    p: DVec3,
) -> usize {
    if quad.face == Face::PosY {
        return SURFACE;
    }
    let n = DVec3::from(quad.face.normal().map(f64::from));
    let inside = p - n * 0.01;
    let (x, y, z) = (
        inside.x.floor() as i32,
        inside.y.floor() as i32,
        inside.z.floor() as i32,
    );
    let w = 1 << quad.level;
    let key = (x.div_euclid(w) * w, z.div_euclid(w) * w, w);
    let top = *tops
        .entry(key)
        .or_insert_with(|| scene.gen.cell_top(key.0, key.1, w));
    match WorldGen::ground_layer(top - y) {
        GroundLayer::Surface => SURFACE,
        GroundLayer::Soil => SOIL,
        GroundLayer::Stone => STONE,
    }
}

/// One distance: the game's frame and level 0's from the same eye.
struct Measured {
    level: u32,
    distance: f64,
    game: Shares,
    level0: Shares,
}

fn measure(scene: &Scene, (level, distance): (u32, f64), material: Material) -> Measured {
    let pose = Pose::at(distance);
    let game = draw(scene, pose, Drawn::Game);
    let reference = draw(scene, pose, Drawn::Level(0));
    Measured {
        level,
        distance,
        game: count(scene, &game, material),
        level0: count(scene, &reference, Material::Game),
    }
}

/// Which bound a [`failures`] entry breaks -- so a test asks for a bound by
/// its kind, not by its wording (issue #475: the see-red test matched "%
/// stone", which only [`Bound::AgainstNear`]'s text holds, and the
/// per-level bound could be deleted with every test green).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Bound {
    /// Too few of a frame's pixels are the mountain for a share.
    Pixels,
    /// Level 0 shows less stone than [`LEVEL_0_STONE`]: the count does not
    /// see it.
    Level0Stone,
    /// The reference frame is not level 0 alone.
    Reference,
    /// The game draws the mountain mostly at another level.
    Level,
    /// [`STONE_POINTS`]: the stone share against level 0's from the same eye.
    AgainstLevel0,
    /// [`NEAR_FAR_POINTS`]: the stone share against the nearest frame's.
    AgainstNear,
}

/// One bound one distance breaks: the level it stands for, which bound, and
/// what was measured.
struct Failure {
    level: u32,
    bound: Bound,
    text: String,
}

/// What fails in `measured` against the bounds: each distance's stone
/// share against level 0's from the same eye, and against the nearest
/// frame's; and that each distance shows the level it stands for, over
/// enough of the frame to be a share.
fn failures(measured: &[Measured]) -> Vec<Failure> {
    let mut out = Vec::new();
    let near = measured[0].game.share(STONE);
    for m in measured {
        let at = format!("{} blocks out (level {})", m.distance, m.level);
        let mut fail = |bound, text: String| {
            out.push(Failure {
                level: m.level,
                bound,
                text: format!("{at}: {text}"),
            })
        };
        if m.game.pixels < 20_000 || m.level0.pixels < 20_000 {
            fail(
                Bound::Pixels,
                format!(
                    "the mountain is {} pixels of the game's frame and {} of level 0's",
                    m.game.pixels, m.level0.pixels
                ),
            );
            continue;
        }
        if m.level0.share(STONE) < LEVEL_0_STONE {
            fail(
                Bound::Level0Stone,
                format!(
                    "level 0 shows {:.1}% of the mountain as stone: the count does not see it",
                    m.level0.share(STONE) * 100.0
                ),
            );
        }
        if m.level0.level[0] != m.level0.pixels {
            fail(
                Bound::Reference,
                "the reference is not level 0 alone".into(),
            );
        }
        let (mostly, share) = m.game.mostly();
        if mostly != m.level || share < 0.8 {
            fail(
                Bound::Level,
                format!(
                    "the game draws it mostly at level {mostly} ({:.0}%)",
                    share * 100.0
                ),
            );
        }
        let (stone, reference) = (m.game.share(STONE), m.level0.share(STONE));
        if (stone - reference).abs() * 100.0 > STONE_POINTS[m.level as usize] {
            fail(
                Bound::AgainstLevel0,
                format!(
                    "{:.1}% of the mountain's pixels are stone; level 0 from the same eye shows {:.1}%",
                    stone * 100.0,
                    reference * 100.0
                ),
            );
        }
        if (stone - near).abs() * 100.0 > NEAR_FAR_POINTS {
            fail(
                Bound::AgainstNear,
                format!(
                    "{:.1}% stone; up close it is {:.1}%",
                    stone * 100.0,
                    near * 100.0
                ),
            );
        }
    }
    out
}

/// The lines of `failed`, one a failure.
fn lines(failed: &[Failure]) -> String {
    failed
        .iter()
        .map(|f| f.text.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

fn table(measured: &[Measured]) -> String {
    let mut s = String::from(
        "| eye, blocks out | level (share of the mountain's pixels) | pixels | stone | soil | surface | level 0 from the same eye: stone / soil / surface |\n|---|---|--:|--:|--:|--:|---|\n",
    );
    for m in measured {
        let (l, share) = m.game.mostly();
        let pct = |sh: &Shares, c: usize| format!("{:.1}%", sh.share(c) * 100.0);
        s += &format!(
            "| {} | {l} ({:.0}%) | {} | {} | {} | {} | {} / {} / {} |\n",
            m.distance,
            share * 100.0,
            m.game.pixels,
            pct(&m.game, STONE),
            pct(&m.game, SOIL),
            pct(&m.game, SURFACE),
            pct(&m.level0, STONE),
            pct(&m.level0, SOIL),
            pct(&m.level0, SURFACE),
        );
    }
    s
}

/// **The owner's mountain is as stony from afar as up close**: at each of
/// [`DISTANCES`], the share of the mountain's pixels that is stone in the
/// game's frame is within [`STONE_POINTS`] of level 0's from the same eye,
/// and within [`NEAR_FAR_POINTS`] of the nearest frame's.
#[test]
fn the_owners_mountain_is_as_stony_from_afar_as_up_close() {
    let scene = Scene::new();
    let measured: Vec<Measured> = DISTANCES
        .iter()
        .map(|&d| measure(&scene, d, Material::Game))
        .collect();
    println!("{}", table(&measured));
    let failed = failures(&measured);
    assert!(failed.is_empty(), "{}", lines(&failed));
}

/// **The measurement sees the owner's mountain as it was**: with main's
/// material rule before #432 ([`Material::Old`]) the levels drawn from
/// afar fail both of [`failures`]' stone bounds -- at levels 2 and 3, each
/// against level 0 from the same eye ([`STONE_POINTS`]; 23 and 40 points
/// over, `docs/PHASE3_ARCHITECTURE.md` §9.15) and against the nearest
/// frame ([`NEAR_FAR_POINTS`]). Without this the test above could pass
/// because nothing it counts is stone, or because a bound no longer
/// fires: each bound is asked for by its kind (issue #475).
#[test]
fn the_mountain_pixels_see_the_old_material_rule() {
    let scene = Scene::new();
    let measured: Vec<Measured> = DISTANCES
        .iter()
        .map(|&d| measure(&scene, d, Material::Old))
        .collect();
    println!("{}", table(&measured));
    let failed = failures(&measured);
    for bound in [Bound::AgainstLevel0, Bound::AgainstNear] {
        let at: Vec<u32> = failed
            .iter()
            .filter(|f| f.bound == bound)
            .map(|f| f.level)
            .collect();
        assert!(
            at.contains(&2) && at.contains(&3),
            "main's material rule should fail {bound:?} at levels 2 and 3, fails it at {at:?}:\n{}",
            lines(&failed)
        );
    }
}

/// [`PEAK`] is the highest column within 128 blocks of the owner's
/// mountain's peak, and its top.
#[test]
fn the_peak_is_the_highest_column_around() {
    let gen = WorldGen::over_test_land(cubara_world::DEFAULT_SEED);
    let mut best = (i32::MIN, 0, 0);
    for z in -3232 - 128..-3232 + 128 {
        for x in -3072 - 128..-3072 + 128 {
            let t = gen.column_top(x, z);
            if t > best.0 {
                best = (t, x, z);
            }
        }
    }
    assert_eq!([best.1, best.0, best.2], PEAK);
}

/// The frames' own arithmetic: a pixel's point is on the line through its
/// centre, at the depth it was drawn at -- the eye's own ray for the middle
/// of the frame, and the peak's point back where the frame put it.
#[test]
fn a_pixel_is_the_point_it_shows() {
    let pose = Pose::at(DISTANCES[2].1);
    let peak = DVec3::new(
        PEAK[0] as f64 + 0.5,
        PEAK[1] as f64 + 1.0,
        PEAK[2] as f64 + 0.5,
    );
    let clip = pose.view_proj() * peak.extend(1.0);
    let (px, py) = (
        (clip.x / clip.w * 0.5 + 0.5) * SIZE.0 as f64,
        (0.5 - clip.y / clip.w * 0.5) * SIZE.1 as f64,
    );
    // The peak is in the middle of every frame.
    assert!((px - SIZE.0 as f64 / 2.0).abs() < 1e-6 && (py - SIZE.1 as f64 / 2.0).abs() < 1e-6);
    // A pixel's point, back from its depth: on its ray, at that depth.
    let (cx, cy) = (SIZE.0 / 2, SIZE.1 / 2);
    let back = pose.point(cx, cy, 1.0 / clip.w);
    let ray = (back - pose.eye).normalize();
    let along = (peak - pose.eye).length();
    assert!(
        back.distance(peak) < along * 0.01,
        "{back:?} against {peak:?}"
    );
    assert!(ray.dot(pose.look) > 0.999);
    // Off the middle too, both ways: points round the peak, projected to
    // their pixel and brought back from their depth, land within a pixel's
    // width of where they were.
    let view = pose.view().inverse();
    let pixel_width = 2.0 * (pose.fov_y / 2.0).tan() * along / SIZE.1 as f64;
    for (right, up) in [(40.0, 0.0), (-55.0, 20.0), (10.0, -30.0), (-25.0, -18.0)] {
        let p = (view * DVec4::new(right, up, -along, 1.0)).truncate();
        let c = pose.view_proj() * p.extend(1.0);
        let (fx, fy) = (
            (c.x / c.w * 0.5 + 0.5) * SIZE.0 as f64,
            (0.5 - c.y / c.w * 0.5) * SIZE.1 as f64,
        );
        let back = pose.point(fx as usize, fy as usize, 1.0 / c.w);
        assert!(
            back.distance(p) < 1.5 * pixel_width,
            "({right}, {up}): {back:?} against {p:?}"
        );
    }
    // Every frame shows the peak's surroundings at the same size: the
    // frame's height at the peak's distance is the nearest frame's.
    let height = |p: Pose| 2.0 * (p.fov_y / 2.0).tan() * (peak - p.eye).length();
    let near = height(Pose::at(DISTANCES[0].1));
    for &(_, d) in &DISTANCES {
        assert!((height(Pose::at(d)) / near - 1.0).abs() < 1e-9, "{d}");
    }
}

/// **The frame cull keeps what the frame shows** ([`in_frame`]): a block
/// seen at a pixel near each edge of the frame, and at its middle, is kept;
/// blocks past each edge, or behind the eye, are not. A cull that is too
/// tight on one side loses ground the frame shows -- in these frames,
/// ground the mountain's own count never reaches, so this is where it is
/// held.
#[test]
fn the_frame_cull_keeps_what_the_frame_shows() {
    let pose = Pose::at(DISTANCES[3].1);
    let vp = pose.view_proj();
    let depth = 1.0 / 600.0;
    let block = |p: DVec3| [p.x.floor() as i32, p.y.floor() as i32, p.z.floor() as i32];
    let (w, h) = SIZE;
    for (px, py) in [
        (w / 2, h / 2),
        (w / 2, 2),
        (w / 2, h - 3),
        (2, h / 2),
        (w - 3, h / 2),
        (3, 3),
        (w - 4, h - 4),
    ] {
        let at = block(pose.point(px, py, depth));
        assert!(
            in_frame(&vp, at, 1),
            "the block seen at pixel ({px}, {py}) is culled"
        );
    }
    // Past each edge by a fifth of the frame, and behind the eye.
    let view = pose.view().inverse();
    let tan = (pose.fov_y / 2.0).tan();
    let aspect = w as f64 / h as f64;
    for (x, y) in [(1.2, 0.0), (-1.2, 0.0), (0.0, 1.2), (0.0, -1.2)] {
        let p =
            (view * DVec4::new(x * 600.0 * tan * aspect, y * 600.0 * tan, -600.0, 1.0)).truncate();
        assert!(
            !in_frame(&vp, block(p), 1),
            "the block past the frame at ({x}, {y}) is kept"
        );
    }
    let behind = (view * DVec4::new(0.0, 0.0, 50.0, 1.0)).truncate();
    assert!(
        !in_frame(&vp, block(behind), 1),
        "the block behind the eye is kept"
    );
}

/// The full table.
#[test]
#[ignore = "the table behind the bounds: cargo test -p cubara mountain_pixels_report -- --ignored --nocapture"]
fn mountain_pixels_report() {
    let scene = Scene::new();
    for (name, material) in [
        ("as built", Material::Game),
        ("main's material rule", Material::Old),
    ] {
        let measured: Vec<Measured> = DISTANCES
            .iter()
            .map(|&d| measure(&scene, d, material))
            .collect();
        println!("### {name}, top rule {:?}\n", cubara_world::TOP_RULE);
        println!("{}", table(&measured));
        let near = &measured[0];
        for m in &measured {
            let levels: Vec<String> = (0..4)
                .map(|l| {
                    format!(
                        "L{l} {:.1}%",
                        m.game.level[l] as f64 * 100.0 / m.game.pixels.max(1) as f64
                    )
                })
                .collect();
            println!(
                "{} blocks out: drawn by {}; stone {:+.2} points against level 0 from there, {:+.2} against up close; stone on tops {:.1}% of the mountain (level 0 {:.1}%), on sides {:.1}% (level 0 {:.1}%); classes {:?}",
                m.distance,
                levels.join(", "),
                (m.game.share(STONE) - m.level0.share(STONE)) * 100.0,
                (m.game.share(STONE) - near.game.share(STONE)) * 100.0,
                m.game.stone_tops as f64 * 100.0 / m.game.pixels.max(1) as f64,
                m.level0.stone_tops as f64 * 100.0 / m.level0.pixels.max(1) as f64,
                (m.game.class[STONE] - m.game.stone_tops) as f64 * 100.0 / m.game.pixels.max(1) as f64,
                (m.level0.class[STONE] - m.level0.stone_tops) as f64 * 100.0 / m.level0.pixels.max(1) as f64,
                CLASSES
            );
        }
        println!();
    }
}
