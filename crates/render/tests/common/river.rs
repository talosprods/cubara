//! A small valley with running water in it: a river that comes down a slope,
//! falls off a cliff into a pool, and runs on out of it. The shapes
//! `docs/WATER_FLOW.md` section 7 gives water, laid here by hand until the
//! mesher makes them (its steps L4 and L6): each corner of the surface at its
//! own height and with its own foam, each face with the way it runs and its
//! speed. The land is real blocks through the real mesher. Shared by
//! `golden.rs` and `water_pictures.rs`.
#![allow(dead_code)]

use std::collections::BTreeMap;

use cubara_render::materials::TextureLayers;
use cubara_render::{MeshedNode, NodeId, TreeModel, WaterMesh};
use cubara_voxel::water::{FALLING, STILL};
use cubara_voxel::{Beside, BlockId, BlockRegistry, Chunk, Face, Mesh, MeshContext, Sheet, Vertex};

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
/// The columns of the pool the fall comes down in front of, by their z.
const FOOT: std::ops::Range<i32> = 5..11;
/// Stones that stand in the river, a block out of the water.
const STONES: [[i32; 2]; 3] = [[19, 8], [27, 6], [34, 9]];

/// The pictures' eyes: over the whole valley, over the river's bank, and by
/// the pool. Each its place and where it looks to.
pub const EYES: [(&str, [f64; 3], [f64; 3]); 3] = [
    ("valley", [76.0, 33.0, 34.0], [42.0, 17.0, 6.0]),
    ("river", [9.5, 31.2, 9.5], [20.0, 24.5, 6.5]),
    ("fall", [60.5, 17.0, 17.0], [41.0, 17.0, 7.5]),
];
/// And a player's: on the bank, at the pool's edge, and beside the lip. Each
/// where the player stands, over the ground, and where he looks to.
pub const PLAYERS: [(&str, [f64; 2], [f64; 3]); 3] = [
    ("bank", [23.5, 11.7], [31.0, 23.6, 6.6]),
    ("pool", [46.5, 18.3], [41.2, 16.6, 8.0]),
    ("top", [38.6, 11.6], [43.6, 13.0, 6.4]),
];

/// The camera of the eye called `name`.
pub fn camera(name: &str) -> Option<(glam::DVec3, glam::Vec3)> {
    let over = EYES.iter().map(|(n, eye, to)| (*n, *eye, *to));
    let players = PLAYERS.iter().map(|(n, [x, z], to)| {
        let feet = ground(x.floor() as i32, z.floor() as i32);
        (*n, [*x, f64::from(feet) + 1.62, *z], *to)
    });
    let (_, eye, to) = over.chain(players).find(|eye| eye.0 == name)?;
    let (eye, to) = (glam::DVec3::from(eye), glam::DVec3::from(to));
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

fn stone(x: i32, z: i32) -> bool {
    STONES.contains(&[x, z])
}

fn wet(x: i32, z: i32) -> bool {
    outside(x, z) < 0.0 && !stone(x, z)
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
    if stone(x, z) {
        return (level + 15).div_euclid(16) + 1;
    }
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
fn block(x: i32, y: i32, z: i32, [grass, soil, stone_block]: [BlockId; 3]) -> BlockId {
    match ground(x, z) - y {
        ..=0 => BlockId::AIR,
        _ if stone(x, z) => stone_block,
        1 if !wet(x, z) => grass,
        1..=3 => soil,
        _ => stone_block,
    }
}

/// The value at `at` of a line through `points`, each a place and its value,
/// from the first to the last.
fn on_line(points: &[[i32; 2]], at: i32) -> i32 {
    let [first, .., last] = points else {
        panic!("a line has two ends")
    };
    let at = at.clamp(first[0], last[0]);
    let next = points.iter().position(|p| p[0] >= at).unwrap().max(1);
    let ([a, from], [b, to]) = (points[next - 1], points[next]);
    from + ((to - from) * (at - a) * 2 + (b - a)).div_euclid((b - a) * 2)
}

/// How much foam is at the corner (x, z) of the river's surface or the
/// pool's, 0 to 15.
fn foam_at(x: i32, z: i32) -> u32 {
    if (FALL..OUTLET).contains(&x) {
        // Whole along the line where the fall comes down, and less and less
        // over the four blocks it drifts from there.
        let from = (x - FALL - 1).max(z - FOOT.end).max(FOOT.start - z).max(0);
        return on_line(&[[0, 15], [1, 12], [2, 8], [3, 4], [4, 0]], from) as u32;
    }
    // As rapid as the river is in the four columns round this corner.
    let near = |c: i32| if x <= FALL { c.min(FALL - 1) } else { c };
    let rapid: i32 = (x - 2..x + 2)
        .map(|c| [0, 5, 8][slope(near(c)).1 as usize])
        .sum::<i32>()
        / 4;
    let lip = if x <= FALL {
        on_line(&[[0, 12], [1, 9], [2, 0]], FALL - x)
    } else {
        0
    };
    // Behind a stone, over three blocks.
    let wakes = STONES.iter().map(|[sx, sz]| {
        let beside = (sz - z).max(z - sz - 1).max(0);
        match x - sx - 1 {
            behind @ 0..3 => [11, 8, 4][behind as usize] - 5 * beside,
            _ => 0,
        }
    });
    wakes.chain([rapid, lip]).max().unwrap() as u32
}

/// Beside which of its sides and corners ground stands out of the water of
/// column (x, z), as [`Vertex::with_beside`] has it.
fn beside(x: i32, z: i32) -> u8 {
    let around = [
        [-1, 0],
        [1, 0],
        [0, -1],
        [0, 1],
        [-1, -1],
        [1, -1],
        [-1, 1],
        [1, 1],
    ];
    around.iter().enumerate().fold(0, |all, (bit, [dx, dz])| {
        let stands = !wet(x + dx, z + dz) && ground(x + dx, z + dz) * 16 > surface(x)[0];
        all | u8::from(stands) << bit
    })
}

/// One face of water: its corners in sixteenths of a block, going round it to
/// the left as seen from outside, each with its foam; the cell it is of; and
/// how it runs.
struct WaterFace {
    corners: [([i32; 3], u32); 4],
    cell: [i32; 3],
    face: Face,
    flow: (u32, u32),
    sheet: Sheet,
    lane: u32,
    beside: u8,
}

/// How far the fall stands out from the cliff `down` sixteenths under the
/// lip: it leaves the river level, bends, and is upright two blocks down.
const BEND: [[i32; 2]; 5] = [[0, 0], [2, 8], [7, 14], [16, 17], [32, 18]];

/// Every face of the valley's water.
fn water_faces() -> Vec<WaterFace> {
    let mut faces = Vec::new();
    let columns = |axis: usize| FROM[axis] * 16..TO[axis] * 16;
    for (x, z) in columns(0).flat_map(|x| columns(2).map(move |z| (x, z))) {
        if !wet(x, z) || (x == FALL && FOOT.contains(&z)) {
            continue;
        }
        let [here, on] = surface(x);
        let flow = if (FALL..OUTLET).contains(&x) {
            // The pool: foam that drifts out from the fall's foot.
            let from = [x - FALL, z - z.clamp(FOOT.start, FOOT.end - 1)];
            let foamy = [0, 1].map(|dx| [0, 1].map(|dz| foam_at(x + dx, z + dz)));
            let drifts = foamy.as_flattened().iter().any(|foam| *foam > 0);
            (if drifts { away(from) } else { STILL }, 0)
        } else {
            (course(x).1, slope(x).1)
        };
        let corner = |dx: i32, dz: i32| {
            let high = if dx == 0 { here } else { on };
            let foam = if flow.0 == STILL {
                0
            } else {
                foam_at(x + dx, z + dz)
            };
            ([(x + dx) * 16, high, (z + dz) * 16], foam)
        };
        faces.push(WaterFace {
            corners: [corner(0, 0), corner(0, 1), corner(1, 1), corner(1, 0)],
            cell: [x, (here - 1).div_euclid(16), z],
            face: Face::PosY,
            flow,
            sheet: Sheet::Water,
            lane: 0,
            beside: if flow.0 == STILL { 0 } else { beside(x, z) },
        });
    }
    fall_faces(&mut faces);
    faces
}

/// The fall, from the lip down to the pool: its top, its body with the two
/// ends, the strands before it, and the mist at its foot.
fn fall_faces(faces: &mut Vec<WaterFace>) {
    let cliff = FALL * 16;
    let foot = LIP - POOL_TOP;
    let bends: Vec<i32> = BEND.iter().map(|b| b[0]).collect();
    // How much foam `down` under the lip: much at the lip and at the foot.
    let body = [
        [0, 13],
        [8, 9],
        [20, 5],
        [foot - 34, 5],
        [foot - 14, 9],
        [foot, 14],
    ];
    let hanging = [[2, 2], [18, 7], [foot - 34, 7], [foot - 14, 11], [foot, 14]];
    // Where a wall is cut: at the bends, and a block high as each cell of it
    // shows its own.
    let rows = |from: i32| {
        let mut cuts: Vec<i32> = (1..foot / 16 + 1).map(|row| row * 16).collect();
        cuts.extend(bends.iter().copied().filter(|b| *b > from));
        cuts.extend([from, foot]);
        cuts.retain(|c| (from..=foot).contains(c));
        cuts.sort();
        cuts.dedup();
        cuts
    };
    let cell = |down: i32, z: i32| [FALL, (LIP - down - 1).div_euclid(16), z];
    let mut push = |corners: [([i32; 3], u32); 4], cell, face, sheet, lane| {
        let flow = match face {
            Face::PosY => (1, slope(FALL - 1).1),
            _ => (FALLING, 3),
        };
        faces.push(WaterFace {
            corners,
            cell,
            face,
            flow,
            sheet,
            lane,
            beside: 0,
        });
    };
    let out = |down: i32| on_line(&BEND, down);
    for z in FOOT {
        let lane = (uneven(3, z) * 255.0) as u32;
        // Over the lip.
        for [a, b] in [[0, 2], [2, 7]] {
            let at = |down: i32, z: i32| {
                let foam = on_line(&body, down) as u32;
                ([cliff + out(down), LIP - down, z * 16], foam)
            };
            let corners = [at(a, z), at(a, z + 1), at(b, z + 1), at(b, z)];
            push(corners, cell(0, z), Face::PosY, Sheet::Water, lane);
        }
        // Down, the strands of each column a little before the body and not
        // all as far.
        let before = 3 + (uneven(7, z) * 3.9) as i32;
        let sheets = [
            (7, &body[..], 0, Sheet::Fall),
            (2, &hanging[..], before, Sheet::Strands),
        ];
        for (from, foams, before, sheet) in sheets {
            for cut in rows(from).windows(2) {
                let at = |down: i32, z: i32| {
                    let before = on_line(&[[0, 0], [20, before]], down);
                    let foam = on_line(foams, down) as u32;
                    ([cliff + out(down) + before, LIP - down, z * 16], foam)
                };
                let corners = [
                    at(cut[1], z + 1),
                    at(cut[1], z),
                    at(cut[0], z),
                    at(cut[0], z + 1),
                ];
                push(
                    corners,
                    cell(cut[0], z),
                    Face::PosX,
                    sheet,
                    lane + before as u32,
                );
            }
        }
        // Mist, in two sheets.
        for (before, high, most) in [(7, 18, 9), (13, 11, 7)] {
            let at = |up: i32, z: i32| {
                let foam = if up == 0 { most } else { 0 };
                ([cliff + 18 + before, POOL_TOP + up, z * 16], foam)
            };
            let corners = [at(0, z + 1), at(0, z), at(high, z), at(high, z + 1)];
            push(
                corners,
                cell(foot - 1, z),
                Face::PosX,
                Sheet::Mist,
                lane + before as u32,
            );
        }
    }
    // The two ends.
    let misty = [[foot - 18, 0], [foot, 9]];
    for (z, face) in [(FOOT.start, Face::NegZ), (FOOT.end, Face::PosZ)] {
        let mut end = |[a, b]: [i32; 2], [low, high]: [[i32; 2]; 2], sheet: Sheet| {
            // From `a` to `b` out from the cliff, `low` and `high` down there.
            let foams = if sheet == Sheet::Mist {
                &misty[..]
            } else {
                &body[..]
            };
            let at = |out: i32, down: i32| {
                (
                    [cliff + out, LIP - down, z * 16],
                    on_line(foams, down) as u32,
                )
            };
            let mut corners = [at(a, low[0]), at(b, low[1]), at(b, high[1]), at(a, high[0])];
            if face == Face::NegZ {
                corners.reverse();
            }
            let inside = if face == Face::NegZ { z } else { z - 1 };
            push(corners, cell(high[0].min(high[1]), inside), face, sheet, 5);
        };
        for [a, b] in [[0, 2], [2, 7], [7, 16]] {
            end([out(a), out(b)], [[16; 2], [a, b]], Sheet::Fall);
        }
        for cut in rows(16).windows(2) {
            // The outer edge leans with the bend.
            let [high, low] = [cut[0], cut[1]];
            let wide = out(low);
            end([0, wide], [[low; 2], [high; 2]], Sheet::Fall);
        }
        end([8, 30], [[foot; 2], [foot - 18; 2]], Sheet::Mist);
    }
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

/// `face` as a quad of the water of the chunk its cell is in.
fn lay(face: &WaterFace, meshes: &mut BTreeMap<[i32; 3], Mesh>) {
    let chunk = face.cell.map(|c| c.div_euclid(16));
    let mesh = meshes.entry(chunk).or_default();
    let start = mesh.vertices.len() as u32;
    for ([x, high, z], foam) in face.corners {
        // The nearest lattice point beside it, and the one over it.
        let beside = |v: i32| (v + 8).div_euclid(16);
        let lattice = [beside(x), (high + 15).div_euclid(16), beside(z)];
        let at = |axis: usize| (lattice[axis] - chunk[axis] * 16) as u32;
        mesh.vertices.push(
            Vertex::new(at(0), at(1), at(2), 3, face.face, 0, 0, 0)
                .with_drop((lattice[1] * 16 - high) as u32)
                .with_flow(face.flow.0, face.flow.1)
                .with_foam(foam)
                .with_shift([x - lattice[0] * 16, z - lattice[2] * 16])
                .with_sheet(face.sheet)
                .with_lane(face.lane)
                .with_beside(face.beside),
        );
    }
    mesh.indices
        .extend([0, 1, 2, 0, 2, 3].map(|corner| start + corner));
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
