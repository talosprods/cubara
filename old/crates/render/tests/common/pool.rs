//! The pool fixture of the water tests (issue #341): the sea's sheet, the
//! hand-made floor under it at a chosen depth, and a frame of the window's
//! own renderer. Shared by `mesh_arena_integration.rs` (which asserts what a
//! pool's pixels are) and `water_pictures.rs` (which only writes them out).
#![allow(dead_code)]

/// One 16 x 16 quad of water surface, as the mesher makes a calm sea's: the
/// top face of a node's water, lowered by the surface's drop. Wound as the
/// mesher winds a face, so that its front is its outside.
pub fn sea_quad(coarser: Vec<cubara_render::NodeId>) -> cubara_render::WaterMesh {
    sea_quad_at(8, coarser)
}

/// [`sea_quad`] with its surface in the node's block row `y`.
pub fn sea_quad_at(y: u32, coarser: Vec<cubara_render::NodeId>) -> cubara_render::WaterMesh {
    let corner = |x: u32, z: u32| {
        cubara_voxel::Vertex::new(x, y, z, 3, cubara_voxel::Face::PosY, 0)
            .with_drop(cubara_voxel::WATER_SURFACE_DROP_16THS)
    };
    cubara_render::WaterMesh {
        mesh: cubara_voxel::Mesh {
            vertices: vec![corner(0, 0), corner(0, 16), corner(16, 16), corner(16, 0)],
            indices: vec![0, 1, 2, 2, 3, 0],
            ..Default::default()
        },
        coarser,
    }
}

/// A wall of water toward -z on the node's own z = 0: sixteen blocks wide
/// and `height` high, its upper edge lowered by `drop` sixteenths.
pub fn water_wall(height: u32, drop: u32) -> cubara_render::WaterMesh {
    let corner = |x: u32, y: u32| {
        let v = cubara_voxel::Vertex::new(x, y, 0, 3, cubara_voxel::Face::NegZ, 0);
        if y == height {
            v.with_drop(drop)
        } else {
            v
        }
    };
    let (w, h) = (16, height);
    cubara_render::WaterMesh {
        mesh: cubara_voxel::Mesh {
            vertices: vec![corner(w, 0), corner(0, 0), corner(0, h), corner(w, h)],
            indices: vec![0, 1, 2, 2, 3, 0],
            ..Default::default()
        },
        coarser: Vec::new(),
    }
}

/// A node of nothing but water: no block of it is drawn, only `water`.
pub fn sea_node(
    id: cubara_render::NodeId,
    origin: [i32; 3],
    water: cubara_render::WaterMesh,
) -> cubara_render::MeshedNode {
    cubara_render::MeshedNode {
        id,
        origin,
        scale: 1.0,
        mesh: cubara_voxel::Mesh::default(),
        late_cover: Default::default(),
        local_aabb: cubara_render::culling::Aabb::new(glam::Vec3::ZERO, glam::Vec3::ZERO),
        trees: Vec::new(),
        tree_model: cubara_render::TreeModel::Oak,
        rise: 0.0,
        water: Some(water),
    }
}

/// A frame of the window's own renderer, with no window.
pub fn sea_frame(
    renderer: &mut cubara_render::Renderer,
    camera: cubara_render::CameraPose,
) -> Vec<u8> {
    renderer.render(
        camera,
        None,
        None,
        &[],
        cubara_render::Hud {
            hotbar: None,
            panel: None,
            health: None,
            breath: None,
            crosshair: false,
            menu: None,
        },
        0.0,
    );
    assert_eq!(renderer.uploads_pending(), 0, "a node waited past a frame");
    renderer
        .read_frame()
        .expect("an offscreen renderer reads its frame back")
        .pixels
}

pub fn differing(a: &[u8], b: &[u8]) -> usize {
    let (a, b) = (a.as_chunks::<4>().0, b.as_chunks::<4>().0);
    a.iter().zip(b).filter(|(a, b)| a != b).count()
}

// ---------------------------------------------------------------------------
// Issue #341: the water's opacity grows with the way the view runs through it.
//
// A pool: a 16 x 16 sheet of water (`sea_quad_at`) and, `depth` blocks under
// it, a floor 1,000 blocks wide (so that an oblique ray through the sheet
// lands on it too). Every pixel of the sheet is then drawn over the floor at
// a way through that the geometry gives, and the test works the expected
// pixel out from `water::path_alpha` and the two frames the pixel is made of
// -- the water's own colour (the same sheet drawn whole, by a join at 1
// block) and the floor's (no water) -- never from the renderer's blend.
// ---------------------------------------------------------------------------

pub const POOL_TOP: i32 = 300;
pub const POOL_W: u32 = 96;
pub const POOL_H: u32 = 72;

pub struct Pool {
    pub renderer: cubara_render::Renderer,
    pub floor_layers: [u32; 3],
    pub camera: cubara_render::CameraPose,
}

impl Pool {
    pub fn new(camera: cubara_render::CameraPose, name: &str) -> Option<Self> {
        let Some((renderer, assets)) = cubara_render::Renderer::offscreen(
            POOL_W,
            POOL_H,
            camera,
            cubara_render::ArenaCapacity::FLOOR,
        ) else {
            cubara_render::headless::skip_or_require_gpu(name);
            return None;
        };
        let l = |n: &str| assets.layers.layer_of(n);
        Some(Self {
            renderer,
            floor_layers: [l("stone"), l("soil"), l("grass_top")],
            camera,
        })
    }

    pub fn node_id(pos: [i32; 3]) -> cubara_render::NodeId {
        cubara_render::NodeId { level: 0, pos }
    }

    /// The pool's water, at [`POOL_TOP`], and the floor `depth` blocks under
    /// it of the texture `floor` (an index into `floor_layers`) -- or none.
    pub fn frame(
        &mut self,
        depth: u32,
        floor: Option<usize>,
        water: bool,
        view: cubara_render::WaterView,
    ) -> Vec<u8> {
        self.renderer.clear_nodes();
        let mut nodes = Vec::new();
        if let Some(floor) = floor {
            let layer = self.floor_layers[floor];
            // A vertex holds a place up to 255 (`cubara_voxel::Vertex`):
            // 250 cells of four blocks, the node's scale.
            let corner = |x: u32, z: u32| {
                cubara_voxel::Vertex::new(x, 0, z, 3, cubara_voxel::Face::PosY, layer)
            };
            let mut mesh = cubara_voxel::Mesh {
                vertices: vec![
                    corner(0, 0),
                    corner(250, 0),
                    corner(250, 250),
                    corner(0, 250),
                ],
                indices: vec![0, 2, 1, 2, 0, 3],
                ..Default::default()
            };
            mesh.group_by_face();
            nodes.push(cubara_render::MeshedNode {
                id: Self::node_id([1, 0, 0]),
                origin: [-500, POOL_TOP - depth as i32, -500],
                scale: 4.0,
                mesh,
                late_cover: Default::default(),
                local_aabb: cubara_render::culling::Aabb::new(
                    glam::Vec3::ZERO,
                    glam::Vec3::new(1000.0, 1.0, 1000.0),
                ),
                trees: Vec::new(),
                tree_model: cubara_render::TreeModel::Oak,
                rise: 0.0,
                water: None,
            });
        }
        if water {
            nodes.push(sea_node(
                Self::node_id([0, 0, 0]),
                [0, POOL_TOP - 8, 0],
                sea_quad_at(8, Vec::new()),
            ));
        }
        self.renderer.apply_node_updates([], nodes);
        self.renderer.set_water_view(view);
        sea_frame(&mut self.renderer, self.camera)
    }

    /// The unit ray through the middle of pixel `(px, py)`.
    pub fn ray(&self, px: u32, py: u32) -> glam::Vec3 {
        let fwd = self.camera.look_dir.normalize();
        let right = fwd.cross(glam::Vec3::Y).normalize();
        let up = right.cross(fwd);
        let tan = (30.0f32).to_radians().tan();
        let ndc_x = (px as f32 + 0.5) / POOL_W as f32 * 2.0 - 1.0;
        let ndc_y = 1.0 - (py as f32 + 0.5) / POOL_H as f32 * 2.0;
        (fwd + right * ndc_x * tan * (POOL_W as f32 / POOL_H as f32) + up * ndc_y * tan).normalize()
    }

    /// The way the ray of a pixel runs between the surface of the sheet
    /// (lowered by its drop) and a floor `depth` blocks under the top.
    pub fn path(&self, px: u32, py: u32, depth: u32) -> f32 {
        let dir = self.ray(px, py);
        let drop = cubara_voxel::WATER_SURFACE_DROP_16THS as f32 / 16.0;
        (depth as f32 - drop) / dir.y.abs()
    }
}

pub fn whole(join_at: f32) -> cubara_render::WaterView {
    cubara_render::WaterView {
        under_water: false,
        depth: 0.0,
        join: Some(join_at),
        clock: 0.0,
        drops: false,
    }
}

pub const NO_JOIN: cubara_render::WaterView = cubara_render::WaterView {
    under_water: false,
    depth: 0.0,
    join: None,
    clock: 0.0,
    drops: false,
};

/// Where the eye is for the two views of a pool: from above and at a low
/// angle, over the sheet's middle.
pub fn pool_camera(low: bool) -> cubara_render::CameraPose {
    let top = POOL_TOP as f64;
    if low {
        cubara_render::CameraPose {
            eye: glam::DVec3::new(8.0, top + 3.0, -20.0),
            look_dir: glam::Vec3::new(0.0, -3.0, 28.0),
        }
    } else {
        cubara_render::CameraPose {
            eye: glam::DVec3::new(8.0, top + 30.0, 8.0),
            look_dir: glam::Vec3::new(0.05, -1.0, 0.03),
        }
    }
}
