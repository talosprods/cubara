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
use cubara_voxel::water::{FALLING, MAX_RUN, SPREADING, STILL};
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
/// How high a chunk is, in sixteenths of a block.
const CHUNK: i32 = 16 * 16;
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

/// The way to the corner (x, z) of the pool from where the fall's water
/// spreads, in halves of a block, as [`Vertex::with_from_foot`] has it.
fn from_foot(x: i32, z: i32) -> [i32; 2] {
    let along = [FOOT.start * 2 + 3, FOOT.end * 2 - 3];
    let z = z * 2;
    [x * 2 - (FALL * 2 - 1), z - z.clamp(along[0], along[1])]
}

/// How far that corner is from the columns the fall comes down in, in
/// quarters of a block.
fn off_foot(x: i32, z: i32) -> i32 {
    let dx = x - x.clamp(FALL, FALL + 1);
    let dz = z - z.clamp(FOOT.start, FOOT.end);
    (((dx * dx + dz * dz) as f32).sqrt() * 4.0).round() as i32
}

/// What `of` has for how rapid the river is, evened out over the four columns
/// round the corners at `x`.
fn evened(x: i32, of: [i32; 3]) -> i32 {
    let near = |c: i32| if x <= FALL { c.min(FALL - 1) } else { c };
    (x - 2..x + 2)
        .map(|c| of[slope(near(c)).1 as usize])
        .sum::<i32>()
        / 4
}

/// How much the river runs at the corners at `x`, 0 to 15: more the more
/// rapid it is, like water that falls at the lip, and like the pool where it
/// comes out of it.
fn run_at(x: i32) -> u32 {
    let river = evened(x, [4, 7, 10]);
    let run = if x <= FALL {
        river.max(on_line(&[[0, 15], [1, 13], [3, 0]], FALL - x))
    } else {
        river.min(on_line(&[[0, 0], [4, 4], [5, 15]], x - OUTLET))
    };
    run as u32
}

/// How much foam is at the corner (x, z) of the river's surface, 0 to 15.
fn foam_at(x: i32, z: i32) -> u32 {
    // As much as the river is rapid.
    let rapid = evened(x, [0, 4, 7]);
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

/// One face of water: its corners, going round it to the left as seen from
/// outside, the cell it is of, and how it runs.
struct WaterFace {
    corners: [Corner; 4],
    cell: [i32; 3],
    face: Face,
    flow: (u32, u32),
    sheet: Sheet,
    beside: u8,
}

/// Where a corner is, in sixteenths; the way a river runs there, 0 for its
/// face's; its foam; how much a top runs there or a fall's lane; and the way
/// there from the fall's foot, in the pool.
#[derive(Clone, Copy, Default)]
struct Corner {
    at: [i32; 3],
    way: u32,
    foam: u32,
    run: u32,
    from_foot: [i32; 2],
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
        let pool = (FALL..OUTLET).contains(&x);
        let corners = [[0, 0], [0, 1], [1, 1], [1, 0]].map(|[dx, dz]| {
            let (cx, cz) = (x + dx, z + dz);
            let high = if dx == 0 { here } else { on };
            if !pool {
                return Corner {
                    at: [cx * 16, high, cz * 16],
                    way: course(cx).1,
                    foam: foam_at(cx, cz),
                    run: run_at(cx),
                    ..Corner::default()
                };
            }
            // Round the fall's foot foam spreads over the pool, whole there
            // and less and less over four blocks, and the water stands a
            // little higher where it comes down.
            let off = off_foot(cx, cz);
            Corner {
                at: [
                    cx * 16,
                    high + on_line(&[[0, 3], [4, 1], [8, 0]], off),
                    cz * 16,
                ],
                way: 0,
                foam: on_line(&[[0, 15], [4, 12], [8, 8], [12, 4], [16, 0]], off) as u32,
                run: on_line(&[[0, 14], [4, 9], [8, 5], [12, 2], [16, 0]], off) as u32,
                from_foot: from_foot(cx, cz),
            }
        });
        let spreads = pool && corners.iter().any(|c| c.foam > 0);
        let still = pool && !spreads;
        faces.push(WaterFace {
            corners: if still {
                corners.map(|c| Corner {
                    at: c.at,
                    ..Corner::default()
                })
            } else {
                corners
            },
            cell: [x, (here - 1).div_euclid(16), z],
            face: Face::PosY,
            flow: match (still, spreads) {
                (true, _) => (STILL, 0),
                (_, true) => (SPREADING, 0),
                _ => (course(x).1, slope(x).1),
            },
            sheet: Sheet::Water,
            beside: if still { 0 } else { beside(x, z) },
        });
    }
    fall_faces(&mut faces);
    faces
}

/// The fall, from the lip down to the pool: its top, its body with the two
/// ends, the strands before it, and the mist at its foot.
fn fall_faces(faces: &mut Vec<WaterFace>) {
    let cliff = FALL * 16;
    let foot = LIP - POOL_TOP - 3;
    let bends: Vec<i32> = BEND.iter().map(|b| b[0]).collect();
    // How much foam `down` under the lip: much at the lip and at the foot.
    let body = [
        [0, 12],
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
    let mut push = |corners: [Corner; 4], cell, face, sheet| {
        faces.push(WaterFace {
            corners,
            cell,
            face,
            flow: match face {
                Face::PosY => (1, slope(FALL - 1).1),
                _ => (FALLING, 3),
            },
            sheet,
            beside: 0,
        });
    };
    let corner = |at: [i32; 3], foam: i32, run: u32| Corner {
        at,
        foam: foam as u32,
        run,
        ..Corner::default()
    };
    let out = |down: i32| on_line(&BEND, down);
    for z in FOOT {
        let lane = (uneven(3, z) * 255.0) as u32;
        // Over the lip.
        for [a, b] in [[0, 2], [2, 7]] {
            let at = |down: i32, z: i32| {
                let place = [cliff + out(down), LIP - down, z * 16];
                corner(place, on_line(&body, down), MAX_RUN)
            };
            let corners = [at(a, z), at(a, z + 1), at(b, z + 1), at(b, z)];
            push(corners, cell(0, z), Face::PosY, Sheet::Water);
        }
        // Down, the strands of each column a little before the body and not
        // all as far. Where their chunk ends they lie on it: the water of two
        // chunks is in no order, so no look may go past a strand of the one to
        // the body of the other.
        let before = 3 + (uneven(7, z) * 3.9) as i32;
        let sheets = [
            (7, &body[..], 0, Sheet::Fall),
            (2, &hanging[..], before, Sheet::Strands),
        ];
        for (from, foams, before, sheet) in sheets {
            for cut in rows(from).windows(2) {
                let at = |down: i32, z: i32| {
                    let over = (LIP - down).rem_euclid(CHUNK);
                    let hangs = on_line(&[[0, 0], [20, before]], down)
                        .min(on_line(&[[0, 0], [16, before]], over.min(CHUNK - over)));
                    let place = [cliff + out(down) + hangs, LIP - down, z * 16];
                    corner(place, on_line(foams, down), lane + before as u32)
                };
                let corners = [
                    at(cut[1], z + 1),
                    at(cut[1], z),
                    at(cut[0], z),
                    at(cut[0], z + 1),
                ];
                push(corners, cell(cut[0], z), Face::PosX, sheet);
            }
        }
        // Mist, in three sheets, the nearest highest.
        for (before, high, most) in [(6, 26, 13), (12, 16, 12), (20, 9, 11)] {
            let at = |up: i32, z: i32| {
                let place = [cliff + 18 + before, POOL_TOP + up, z * 16];
                corner(place, if up == 0 { most } else { 0 }, lane + before as u32)
            };
            let corners = [at(0, z + 1), at(0, z), at(high, z), at(high, z + 1)];
            push(corners, cell(foot - 1, z), Face::PosX, Sheet::Mist);
        }
    }
    // The two ends.
    let misty = [[foot - 20, 0], [foot, 12]];
    for (z, face) in [(FOOT.start, Face::NegZ), (FOOT.end, Face::PosZ)] {
        let mut end = |[a, b]: [i32; 2], [low, high]: [[i32; 2]; 2], sheet: Sheet| {
            // From `a` to `b` out from the cliff, `low` and `high` down there.
            let foams = if sheet == Sheet::Mist {
                &misty[..]
            } else {
                &body[..]
            };
            let at = |out: i32, down: i32| {
                let place = [cliff + out, LIP - down, z * 16];
                corner(place, on_line(foams, down), 5)
            };
            let mut corners = [at(a, low[0]), at(b, low[1]), at(b, high[1]), at(a, high[0])];
            if face == Face::NegZ {
                corners.reverse();
            }
            let inside = if face == Face::NegZ { z } else { z - 1 };
            push(corners, cell(high[0].min(high[1]), inside), face, sheet);
        };
        for [a, b] in [[0, 2], [2, 7], [7, 16]] {
            end([out(a), out(b)], [[16; 2], [a, b]], Sheet::Fall);
        }
        for cut in rows(16).windows(2) {
            // The outer edge leans with the bend.
            let [high, low] = [cut[0], cut[1]];
            end([0, out(low)], [[low; 2], [high; 2]], Sheet::Fall);
        }
        end([8, 36], [[foot; 2], [foot - 20; 2]], Sheet::Mist);
    }
}

/// `face` as a quad of the water of the chunk its cell is in.
fn lay(face: &WaterFace, meshes: &mut BTreeMap<[i32; 3], Mesh>) {
    let chunk = face.cell.map(|c| c.div_euclid(16));
    let mesh = meshes.entry(chunk).or_default();
    let start = mesh.vertices.len() as u32;
    for corner in face.corners {
        let [x, high, z] = corner.at;
        // The nearest lattice point beside it, and the one over it.
        let beside = |v: i32| (v + 8).div_euclid(16);
        let lattice = [beside(x), (high + 15).div_euclid(16), beside(z)];
        let at = |axis: usize| (lattice[axis] - chunk[axis] * 16) as u32;
        let way = match corner.way {
            0 => face.flow.0,
            way => way,
        };
        let vertex = Vertex::new(at(0), at(1), at(2), 3, face.face, 0, 0, 0)
            .with_drop((lattice[1] * 16 - high) as u32)
            .with_flow(way, face.flow.1)
            .with_foam(corner.foam)
            .with_sheet(face.sheet)
            .with_beside(face.beside);
        let vertex = if face.flow.0 == SPREADING {
            vertex.with_from_foot(corner.from_foot)
        } else {
            vertex.with_shift([x - lattice[0] * 16, z - lattice[2] * 16])
        };
        mesh.vertices.push(match face.sheet {
            Sheet::Water => vertex.with_run(corner.run),
            _ => vertex.with_lane(corner.run),
        });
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
