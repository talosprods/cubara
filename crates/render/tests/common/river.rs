//! A small valley with running water in it: a river that comes down a slope,
//! falls off a cliff into a pool, and runs on out of it. The shapes
//! `docs/WATER_FLOW.md` section 7 gives water, laid here by hand until the
//! mesher makes them (its step L4): each corner of the surface at its own
//! height, each face with the way it runs, its speed and its foam. The land
//! is real blocks through the real mesher. Shared by `golden.rs` and
//! `water_pictures.rs`.
#![allow(dead_code)]

use std::collections::BTreeMap;

use cubara_render::materials::TextureLayers;
use cubara_render::{MeshedNode, NodeId, TreeModel, WaterMesh};
use cubara_voxel::water::{FALLING, STILL};
use cubara_voxel::{Beside, BlockId, BlockRegistry, Chunk, Face, Mesh, MeshContext, Vertex};

/// The chunks the valley fills, from and to, x, y and z.
const FROM: [i32; 3] = [0, 0, -3];
const TO: [i32; 3] = [6, 3, 4];

/// The column the river falls down, the first past the cliff.
const FALL: i32 = 40;
/// Where the lower river leaves the pool.
const OUTLET: i32 = 58;
/// The middle of the pool: its x, and the z the fall and the pool share.
const POOL: (i32, i32) = (50, 8);
/// How high the river stands over the lip, and the pool, in sixteenths of a
/// block from the valley's floor: the pool as the sea stands, two sixteenths
/// under the top of its cell.
const LIP: i32 = 22 * 16;
const POOL_TOP: i32 = 13 * 16 - 2;

/// The pictures' eyes: over the whole valley, on the river's bank, and by the
/// pool. Each its place and where it looks to.
pub const EYES: [(&str, [f64; 3], [f64; 3]); 3] = [
    ("valley", [76.0, 33.0, 34.0], [42.0, 17.0, 6.0]),
    ("river", [9.5, 31.2, 9.5], [20.0, 24.5, 6.5]),
    ("fall", [60.5, 17.0, 17.0], [41.0, 17.0, 7.5]),
];

/// The camera of the eye called `name`.
pub fn camera(name: &str) -> Option<(glam::DVec3, glam::Vec3)> {
    let (_, eye, to) = EYES.iter().find(|eye| eye.0 == name)?;
    let (eye, to) = (glam::DVec3::from(*eye), glam::DVec3::from(*to));
    Some((eye, (to - eye).as_vec3()))
}

/// What the river does at column x: how far it comes down in the block that
/// starts there, in sixteenths, and with that how rapid it is, 0 to 2
/// (`docs/WATER_FLOW.md` section 7.3's table).
fn slope(x: i32) -> (i32, u32) {
    match x {
        16..30 => (2, 1),
        30..FALL => (4, 2),
        66..74 => (3, 1),
        FALL..OUTLET => (0, 0),
        _ => (1, 0),
    }
}

/// The heights of the water's surface over column x, in sixteenths: where
/// the column starts and where it ends. The fall's own column stands at the
/// pool's height, and [`water_faces`] lays the fall over it.
fn surface(x: i32) -> [i32; 2] {
    let down = |columns: std::ops::Range<i32>| columns.map(|x| slope(x).0).sum::<i32>();
    if x < FALL {
        [LIP + down(x..FALL), LIP + down(x + 1..FALL)]
    } else {
        [POOL_TOP - down(FALL..x), POOL_TOP - down(FALL..x + 1)]
    }
}

/// The river's middle at column x, and the way it runs there: it comes in
/// across the grid, turns to +x, and leaves across it the other way.
fn course(x: i32) -> (i32, u32) {
    match x {
        ..14 => (POOL.1 - (14 - x), 2),
        76.. => (POOL.1 - (x - 76), 8),
        _ => (POOL.1, 1),
    }
}

/// How far column (x, z) is outside the water, in blocks: 0 and less in it.
fn outside(x: i32, z: i32) -> f32 {
    let (middle, _) = course(x);
    let half = if x < OUTLET { 3.0 } else { 2.5 };
    let river = ((z - middle) as f32 + 0.5).abs() - half;
    if x < FALL {
        return river;
    }
    let (px, pz) = ((x - POOL.0) as f32 + 0.5, (z - POOL.1) as f32 + 0.5);
    let pool = ((px / 11.0).powi(2) + (pz / 10.0).powi(2)).sqrt() * 10.5 - 10.5;
    if x >= OUTLET {
        pool.min(river)
    } else {
        pool
    }
}

fn wet(x: i32, z: i32) -> bool {
    outside(x, z) < 0.0
}

/// 0 to 1 by the column, so that a bank is not a ruler.
fn uneven(x: i32, z: i32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x9E37_79B9) ^ (z as u32).wrapping_mul(0x85EB_CA6B);
    h = (h ^ (h >> 15)).wrapping_mul(0x2C1B_3C6D);
    ((h >> 16) & 0xFF) as f32 / 255.0
}

/// How many blocks of ground stand at column (x, z).
fn ground(x: i32, z: i32) -> i32 {
    let [level, _] = surface(x);
    let out = outside(x, z);
    if out < 0.0 {
        // The bed: a block of water at the edge, three in the middle.
        return level.div_euclid(16) - (1.0 - out * 0.8).min(3.0) as i32;
    }
    // The bank, no lower than the water beside it, and the land up from it,
    // steep at first.
    let rise = (out * 0.4).min(3.0 + out * 0.1);
    (level + 15).div_euclid(16) + (rise + uneven(x, z) * 0.7) as i32
}

/// The valley's block at (x, y, z), of `[grass, soil, stone]`.
fn block(x: i32, y: i32, z: i32, [grass, soil, stone]: [BlockId; 3]) -> BlockId {
    match ground(x, z) - y {
        ..=0 => BlockId::AIR,
        1 if !wet(x, z) => grass,
        1..=3 => soil,
        _ => stone,
    }
}

/// One face of water: its corners in blocks across and sixteenths up, going
/// round it to the left as seen from outside, and how it runs.
struct WaterFace {
    corners: [[i32; 3]; 4],
    face: Face,
    flow: (u32, u32),
    foam: u32,
}

/// Every face of the valley's water.
fn water_faces() -> Vec<WaterFace> {
    let mut faces = Vec::new();
    let columns = |axis: usize| FROM[axis] * 16..TO[axis] * 16;
    let foot = POOL.1 - 3..POOL.1 + 3;
    for (x, z) in columns(0).flat_map(|x| columns(2).map(move |z| (x, z))) {
        if !wet(x, z) {
            continue;
        }
        let top = |[here, on]: [i32; 2], flow, foam| WaterFace {
            corners: [
                [x, here, z],
                [x, here, z + 1],
                [x + 1, on, z + 1],
                [x + 1, on, z],
            ],
            face: Face::PosY,
            flow,
            foam,
        };
        if x == FALL && foot.contains(&z) {
            // The water comes over the lip as white as the river is there,
            // and down, a block out from the cliff, onto the pool.
            let over = [LIP, LIP - 10];
            let rapid = slope(x - 1).1;
            faces.push(top(over, (1, rapid), rapid));
            let mut side = |face, [a, b]: [[i32; 2]; 2], tops: [i32; 2]| {
                faces.push(WaterFace {
                    corners: [
                        [a[0], POOL_TOP, a[1]],
                        [b[0], POOL_TOP, b[1]],
                        [b[0], tops[1], b[1]],
                        [a[0], tops[0], a[1]],
                    ],
                    face,
                    flow: (FALLING, 3),
                    foam: 2,
                })
            };
            side(Face::PosX, [[x + 1, z + 1], [x + 1, z]], [over[1]; 2]);
            if z == foot.start {
                side(Face::NegZ, [[x + 1, z], [x, z]], [over[1], over[0]]);
            }
            if z == foot.end - 1 {
                side(Face::PosZ, [[x, z + 1], [x + 1, z + 1]], over);
            }
            continue;
        }
        let (flow, foam) = if (FALL..OUTLET).contains(&x) {
            // The pool: foam that drifts out from the fall's foot.
            let from = [x - FALL, z - z.clamp(foot.start, foot.end - 1)];
            match from[0].max(from[1].abs()) {
                1 => ((away(from), 0), 3),
                2 => ((away(from), 0), 1),
                _ => ((STILL, 0), 0),
            }
        } else {
            let rapid = slope(x).1;
            ((course(x).1, rapid), rapid)
        };
        faces.push(top(surface(x), flow, foam));
    }
    faces
}

/// Which of the eight ways points along `[dx, dz]`.
fn away([dx, dz]: [i32; 2]) -> u32 {
    match (dx.signum(), dz.signum()) {
        (1, 0) => 1,
        (1, 1) => 2,
        (0, 1) => 3,
        (-1, 1) => 4,
        (-1, 0) => 5,
        (-1, -1) => 6,
        (0, -1) => 7,
        (1, -1) => 8,
        _ => STILL,
    }
}

/// `face` as a quad of the water of the chunk it is in, or of several where
/// it goes down through more than one: a wall is cut a block high, as each
/// cell of it shows its own.
fn lay(face: &WaterFace, meshes: &mut BTreeMap<[i32; 3], Mesh>) {
    let high = |c: &[i32; 3]| c[1];
    let top = face.corners.iter().map(high).max().unwrap();
    let foot = face.corners.iter().map(high).min().unwrap();
    // The row of the highest corner, and for a wall every row down to its
    // foot; a sloping top is one quad even where a corner is a row lower.
    let highest = (top - 1).div_euclid(16);
    let lowest = match face.face {
        Face::PosY => highest,
        _ => foot.div_euclid(16),
    };
    for row in lowest..=highest {
        let corners = face.corners.map(|[x, h, z]| match face.face {
            Face::PosY => [x, h, z],
            _ => [x, h.clamp(row * 16, (row + 1) * 16), z],
        });
        let near = |axis: usize| corners.iter().map(|c| c[axis]).min().unwrap();
        // The cell a face is of is behind it: a face toward +x or +z is at
        // its far side.
        let cell = [
            near(0) - i32::from(face.face == Face::PosX),
            row,
            near(2) - i32::from(face.face == Face::PosZ),
        ];
        let chunk = cell.map(|c| c.div_euclid(16));
        let mesh = meshes.entry(chunk).or_default();
        let start = mesh.vertices.len() as u32;
        for [x, h, z] in corners {
            let y = (h + 15).div_euclid(16);
            let at = |v: i32, axis: usize| (v - chunk[axis] * 16) as u32;
            let (x, z) = (at(x, 0), at(z, 2));
            mesh.vertices.push(
                Vertex::new(x, at(y, 1), z, 3, face.face, 0, z, x)
                    .with_drop((y * 16 - h) as u32)
                    .with_flow(face.flow.0, face.flow.1)
                    .with_foam(face.foam),
            );
        }
        mesh.indices
            .extend([0, 1, 2, 0, 2, 3].map(|corner| start + corner));
    }
}

/// The valley, chunk by chunk, with its water.
pub fn valley(registry: &BlockRegistry) -> Vec<MeshedNode> {
    let layers = TextureLayers::from_registry(registry);
    let ctx = MeshContext {
        registry,
        layer_of: &|name| layers.layer_of(name),
    };
    let blocks = ["cubara:grass", "cubara:soil", "cubara:stone"]
        .map(|name| registry.id_of(name).expect("the game's own blocks"));
    let mut water = BTreeMap::new();
    for face in water_faces() {
        lay(&face, &mut water);
    }
    let mut nodes = Vec::new();
    for x in FROM[0]..TO[0] {
        for y in FROM[1]..TO[1] {
            for z in FROM[2]..TO[2] {
                let pos = [x, y, z];
                let origin = pos.map(|c| c * 16);
                let at = |x: i32, y: i32, z: i32| {
                    block(origin[0] + x, origin[1] + y, origin[2] + z, blocks)
                };
                let solid = |x: i32, y: i32, z: i32| at(x, y, z) != BlockId::AIR;
                let mesh = Chunk::from_fn(|x, y, z| at(x as i32, y as i32, z as i32))
                    .build_mesh_morph(
                        &ctx,
                        solid,
                        |_, _, _| false,
                        solid,
                        |_, _, _| Beside::Open,
                        None,
                    )
                    .opaque;
                let water = water.remove(&pos).map(|mesh| WaterMesh {
                    mesh,
                    coarser: Vec::new(),
                });
                if mesh.indices.is_empty() && water.is_none() {
                    continue;
                }
                nodes.push(MeshedNode {
                    id: NodeId { level: 0, pos },
                    origin,
                    scale: 1.0,
                    mesh,
                    late_cover: Default::default(),
                    local_aabb: cubara_render::Aabb::new(glam::Vec3::ZERO, glam::Vec3::splat(16.0)),
                    trees: Vec::new(),
                    tree_model: TreeModel::Oak,
                    rise: 0.0,
                    water,
                });
            }
        }
    }
    assert!(water.is_empty(), "water outside the valley's chunks");
    nodes
}
