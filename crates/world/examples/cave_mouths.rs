//! Where the caves of the cracks open in the land, counted, and where to stand to look
//! at them (`docs/CAVES.md` §10, step 2, and §11, sets 2 and 3).
//!
//! ```text
//! cargo run --release -p cubara-world --example cave_mouths
//! ```
//!
//! A **mouth** is the blocks of cave, touching each other, that have open air beside
//! them over lower ground. They are counted round each of the gate's four eyes, a
//! square kilometre each, and in the walls of a canyon, by the kilometre. A wall is
//! as long as its contour is at the height asked.
//!
//! After the numbers come the places, each as what `--screenshot` wants to know:
//! `--eye X,Y,Z --look DX,DY,DZ`. Among them the shortest ways on foot from a mouth to a
//! great hall, with what a person sees on the way. Last comes what the caves add to the
//! nodes that such a wall runs through.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::time::{Duration, Instant};

use cubara_voxel::{BlockId, ChunkCoord};

use cubara_world::cracks::{Network, Piece, STOREY, STOREY_BASE, WHOLE};
use cubara_world::eyes;
use cubara_world::map::maps::VALLEY_SQUARE;
use cubara_world::node::NodeKey;
use cubara_world::{OreSet, TerrainBlocks, World, WorldGen, DEFAULT_SEED, GROUND_DIRECTIONS};

/// The canyon that the picture `canyon_from_the_rim` shows.
const CANYON: [i32; 2] = [108_950, 29_730];
/// How high a player's eyes are over his feet.
const EYE: f64 = 1.62;
/// What a tile of land asks at once.
const TILE: i32 = 64;
/// How far off a mouth is drawn, in blocks: only the finest level has them.
const DRAWN: f64 = 130.0;
/// The cosine of half the angle that a picture shows.
const VIEW: f64 = 0.82;
/// How near an eye comes to a mouth at the least, in blocks.
const NEAR: i32 = 15;
/// How many blocks of floor a way in is looked for on.
const FLOOR: usize = 60_000;

struct Mouth {
    /// Its blocks, and under each how high its own column stands over it.
    blocks: BTreeMap<[i32; 3], i32>,
    /// The way out, and the ground there.
    out: [i32; 2],
    ground: i32,
}

impl Mouth {
    fn floor(&self) -> i32 {
        self.blocks.keys().map(|b| b[1]).min().expect("a block")
    }

    /// The rows it has at its highest.
    fn high(&self) -> i32 {
        let mut columns: BTreeMap<[i32; 2], i32> = BTreeMap::new();
        for [x, _, z] in self.blocks.keys() {
            *columns.entry([*x, *z]).or_default() += 1;
        }
        columns.into_values().max().expect("a block")
    }

    fn middle(&self) -> [f64; 3] {
        let n = self.blocks.len() as f64;
        [0, 1, 2].map(|a| {
            self.blocks
                .keys()
                .map(|b| f64::from(b[a]) + 0.5)
                .sum::<f64>()
                / n
        })
    }
}

/// The land of a square, as heights.
struct Land {
    min: [i32; 2],
    side: i32,
    tops: Vec<i32>,
}

impl Land {
    fn top(&self, x: i32, z: i32) -> Option<i32> {
        let (i, j) = (x - self.min[0], z - self.min[1]);
        let is_in = (0..self.side).contains(&i) && (0..self.side).contains(&j);
        is_in.then(|| self.tops[(j * self.side + i) as usize])
    }

    /// How long the contour at this height is, in blocks. A line on a lattice crosses
    /// `4 / pi` times as many sides as it is long, over all its directions.
    fn contour(&self, y: i32) -> f64 {
        let mut crossed = 0;
        for z in self.min[1]..self.min[1] + self.side {
            for x in self.min[0]..self.min[0] + self.side {
                let is_over = |x, z| self.top(x, z).map(|top| top >= y);
                let here = is_over(x, z);
                for there in [is_over(x + 1, z), is_over(x, z + 1)] {
                    crossed += u32::from(there.is_some() && there != here);
                }
            }
        }
        f64::from(crossed) * std::f64::consts::FRAC_PI_4
    }
}

/// The blocks of cave that have open air beside them: how high their own column stands
/// over each, the way out and the ground there.
type Open = BTreeMap<[i32; 3], (i32, [i32; 2], i32)>;

/// The land of a square, and every block of a cave in it that has open air beside it.
fn openings(gen: &WorldGen, middle: [i32; 2], side: i32) -> (Land, Open) {
    let min = middle.map(|v| v - side / 2);
    let mut land = Land {
        min,
        side,
        tops: vec![0; (side * side) as usize],
    };
    let mut open = Open::new();
    for z0 in (min[1]..min[1] + side).step_by(TILE as usize) {
        for x0 in (min[0]..min[0] + side).step_by(TILE as usize) {
            let tile = gen.tiled([x0 - 1, z0 - 1], [x0 + TILE, z0 + TILE]);
            for z in z0..z0 + TILE {
                for x in x0..x0 + TILE {
                    let top = tile.surface_height(x, z);
                    land.tops[((z - min[1]) * side + x - min[0]) as usize] = top;
                    let beside =
                        |[dx, dz]: [i32; 2]| (tile.surface_height(x + dx, z + dz), [dx, dz]);
                    let (low, out) = GROUND_DIRECTIONS
                        .map(beside)
                        .into_iter()
                        .min()
                        .expect("four");
                    for y in low + 1..=top {
                        if !tile.solid_on(x, y, z, top) {
                            open.insert([x, y, z], (top - y, out, low));
                        }
                    }
                }
            }
        }
    }
    (land, open)
}

/// The blocks that touch each other, by a side, an edge or a corner, put together.
fn mouths(mut open: Open) -> Vec<Mouth> {
    let mut all = Vec::new();
    while let Some((first, (over, out, ground))) = open.pop_first() {
        let mut mouth = Mouth {
            blocks: BTreeMap::from([(first, over)]),
            out,
            ground,
        };
        let mut next = VecDeque::from([first]);
        while let Some([x, y, z]) = next.pop_front() {
            for k in 0..27 {
                let near = [x + k % 3 - 1, y + k / 3 % 3 - 1, z + k / 9 - 1];
                if let Some((over, _, ground)) = open.remove(&near) {
                    mouth.blocks.insert(near, over);
                    mouth.ground = mouth.ground.max(ground);
                    next.push_back(near);
                }
            }
        }
        all.push(mouth);
    }
    all
}

/// Whether nothing solid stands between an eye and what it looks at, but for the last
/// two blocks.
fn sees(gen: &WorldGen, eye: [f64; 3], at: [f64; 3]) -> bool {
    let far = distance(eye, at);
    let steps = ((far - 2.0) * 4.0).max(0.0) as i32;
    (0..steps).all(|k| {
        let part = f64::from(k) / 4.0 / far;
        let [x, y, z] = [0, 1, 2].map(|a| (eye[a] + (at[a] - eye[a]) * part).floor() as i32);
        !gen.is_solid(x, y, z)
    })
}

fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f64>().sqrt()
}

/// What `--screenshot` wants to know of an eye that looks at a place.
fn view(eye: [f64; 3], at: [f64; 3]) -> String {
    let far = distance(eye, at);
    let look = [0, 1, 2].map(|a| (at[a] - eye[a]) / far);
    let list = |v: [f64; 3]| v.map(|v| format!("{v:.2}")).join(",");
    format!("--eye {} --look {}", list(eye), list(look))
}

/// The eye of a player on the ground, as far out of a mouth as there is a place to see
/// it from, up to `far` blocks.
fn from_the_ground(gen: &WorldGen, mouth: &Mouth, far: i32) -> Option<[f64; 3]> {
    let at = mouth.middle();
    let side = [-mouth.out[1], mouth.out[0]];
    let places = (NEAR..=far).rev().step_by(4).flat_map(|k| {
        [0, 8, -8, 16, -16].map(move |s| [0, 1].map(|a| mouth.out[a] * k + side[a] * s))
    });
    let eyes = places.map(|[dx, dz]| {
        let [x, z] = [at[0] as i32 + dx, at[2] as i32 + dz];
        let ground = f64::from(gen.surface_height(x, z) + 1);
        [f64::from(x) + 0.5, ground + EYE, f64::from(z) + 0.5]
    });
    let column = |eye: &[f64; 3]| gen.column(eye[0].floor() as i32, eye[2].floor() as i32);
    let is_dry = |eye: &[f64; 3]| column(eye).water_top.is_none();
    eyes.into_iter()
        .find(|eye| is_dry(eye) && sees(gen, *eye, at))
}

/// An eye in the air that sees a mouth, `far` blocks out of it and half as much over it.
fn from_the_air(gen: &WorldGen, mouth: &Mouth, far: f64) -> Option<[f64; 3]> {
    let at = mouth.middle();
    let out = mouth.out.map(f64::from);
    let eyes = [0.0, 0.4, -0.4, 0.8, -0.8].map(|side| {
        let way = [out[0] - out[1] * side, out[1] + out[0] * side];
        [
            at[0] + way[0] * far,
            at[1] + far / 2.0,
            at[2] + way[1] * far,
        ]
    });
    eyes.into_iter().find(|eye| sees(gen, *eye, at))
}

/// The eye of a person in a boat on running water: the nearest one that sees a mouth.
fn from_the_river(gen: &WorldGen, mouth: &Mouth) -> Option<[f64; 3]> {
    let at = mouth.middle();
    let far = DRAWN as i32 / 4;
    let row = |i: i32| (-far..=far).map(move |j| [i * 4, j * 4]);
    let off = |[i, j]: &[i32; 2]| i * i + j * j;
    let mut places: Vec<[i32; 2]> = (-far..=far).flat_map(row).collect();
    places.retain(|place| off(place) >= NEAR * NEAR);
    places.sort_by_key(off);
    places.into_iter().find_map(|[dx, dz]| {
        let [x, z] = [at[0] as i32 + dx, at[2] as i32 + dz];
        let column = gen.column(x, z);
        let top = column.water_top.filter(|_| column.flow != 0)?;
        let eye = [
            f64::from(x) + 0.5,
            f64::from(top + 1) + EYE,
            f64::from(z) + 0.5,
        ];
        sees(gen, eye, at).then_some(eye)
    })
}

/// The mouths of a square, by the kilometre or by the square kilometre.
fn count(name: &str, land: &Land, open: &Open) -> Vec<Mouth> {
    let all = mouths(open.clone());
    // With the land's roof of eight on the bare rock too, in the same blocks.
    let deep = open.iter().filter(|(_, (over, _, _))| *over >= 8);
    let deep = mouths(deep.map(|(at, of)| (*at, *of)).collect());
    let tall = |mouths: &[Mouth]| mouths.iter().filter(|m| m.high() >= 2).count();
    let level = all
        .iter()
        .filter(|m| m.high() >= 2 && m.floor() - m.ground <= 2);
    let km2 = (f64::from(land.side) / 1_000.0).powi(2);
    println!(
        "{name}: {} mouths, {} two blocks high or more, {} of them on foot from the ground \
         beside; with a roof of eight everywhere {} and {}; {km2:.2} km2",
        all.len(),
        tall(&all),
        level.count(),
        deep.len(),
        tall(&deep),
    );
    all
}

/// The mouths two blocks high or more, and those that nobody gets through.
fn tall_and_slits(mouths: Vec<Mouth>) -> (Vec<Mouth>, Vec<Mouth>) {
    mouths.into_iter().partition(|m| m.high() >= 2)
}

/// The mouths of one kind.
fn those(mouths: &[Mouth], is_one: impl Fn(&Mouth) -> bool) -> Vec<&Mouth> {
    mouths.iter().filter(|m| is_one(m)).collect()
}

/// The largest of these mouths, and where to stand to look at them.
fn views(gen: &WorldGen, name: &str, mouths: &[&Mouth], [most, far]: [i32; 2]) {
    let mut best = mouths.to_vec();
    best.sort_by_key(|m| (-(m.blocks.len() as i32), m.floor()));
    for mouth in best.into_iter().take(most as usize) {
        let at = mouth.middle();
        let [x, y, z] = at.map(|v| v.floor() as i32);
        println!(
            "  {name}: {} blocks at {x},{y},{z}, {} over the ground beside",
            mouth.blocks.len(),
            mouth.floor() - mouth.ground - 1
        );
        for (from, eye) in [
            ("ground", from_the_ground(gen, mouth, far)),
            ("river", from_the_river(gen, mouth)),
            ("air", from_the_air(gen, mouth, f64::from(far))),
        ] {
            if let Some(eye) = eye {
                println!("    {from}: {}", view(eye, at));
            }
        }
    }
}

/// Whether a person can stand in a block: rock under it, air in it and over it.
fn stands(gen: &WorldGen, [x, y, z]: [i32; 3]) -> bool {
    gen.is_solid(x, y - 1, z) && (y..y + 2).all(|row| !gen.is_solid(x, row, z))
}

/// Where a person comes who takes a step: up a block with a jump, or down three at most.
/// Under the ground alone.
fn step(gen: &WorldGen, [x, y, z]: [i32; 3], [dx, dz]: [i32; 2]) -> Option<[i32; 3]> {
    let there = [0, 1, -1, -2, -3].map(|dy| [x + dx, y + dy, z + dz]);
    there.into_iter().find(|&at @ [i, row, k]| {
        // His head goes over the higher of the two floors.
        let head = row.max(y) + 1;
        stands(gen, at)
            && (row..=head).all(|row| !gen.is_solid(i, row, k))
            && !gen.is_solid(x, head, z)
            && row < gen.surface_height(i, k)
    })
}

/// The shortest way on foot from a mouth to a place, block by block.
fn way_in(
    gen: &WorldGen,
    mouth: &Mouth,
    is_there: &dyn Fn([i32; 3]) -> bool,
) -> Option<Vec<[i32; 3]>> {
    let floor = mouth.blocks.keys().filter(|at| stands(gen, **at));
    let first = *floor.min_by_key(|at| at[1])?;
    let mut before = BTreeMap::from([(first, first)]);
    let mut next = VecDeque::from([first]);
    while let Some(at) = next.pop_front().filter(|_| before.len() < FLOOR) {
        if is_there(at) {
            let back = |at: &[i32; 3]| Some(before[at]).filter(|other| other != at);
            let mut way: Vec<_> = std::iter::successors(Some(at), back).collect();
            way.reverse();
            return Some(way);
        }
        for to in GROUND_DIRECTIONS
            .into_iter()
            .filter_map(|way| step(gen, at, way))
        {
            before.entry(to).or_insert_with(|| {
                next.push_back(to);
                at
            });
        }
    }
    None
}

/// The eye of a person at a place on a way, in the middle of the passage: over the block
/// of floor near it that has the most air round it.
fn eye_near(gen: &WorldGen, at: [i32; 3]) -> [f64; 3] {
    let eye = |[x, y, z]: [i32; 3]| {
        let [x, z] = [x, z].map(|v| f64::from(v) + 0.5);
        [x, f64::from(y) + EYE, z]
    };
    let air = |[x, y, z]: [i32; 3]| {
        let is_free = |r: &i32| {
            let round = GROUND_DIRECTIONS.map(|[dx, dz]| [x + dx * r, z + dz * r]);
            round.iter().all(|&[i, k]| !gen.is_solid(i, y + 1, k))
        };
        (1..12).take_while(is_free).count()
    };
    let near = (0..49).map(|k| [at[0] + k % 7 - 3, at[1], at[2] + k / 7 - 3]);
    let floor = near.filter(|&to| stands(gen, to) && sees(gen, eye(at), eye(to)));
    eye(floor.max_by_key(|&to| air(to)).unwrap_or(at))
}

/// The shortest ways on foot from these mouths to a great hall, and what a person sees
/// who takes one: every sixteen blocks as far along it as he sees, near its beginning the
/// mouth behind him, and at its end the hall.
fn ways_to_a_hall(gen: &WorldGen, land: &Land, mouths: &[&Mouth]) {
    let valley = |square: [i32; 2]| gen.maps().valley_level(square);
    let [x0, z0] = land.min;
    let high = land.tops.iter().copied().max().unwrap_or(0);
    let max = [x0 + land.side, high, z0 + land.side];
    let cracks = Network::new(gen.maps().seed()).over(&valley, [x0, 0, z0], max);
    let hall = |piece: &Piece| match *piece {
        Piece::Room {
            at, floor, radii, ..
        } if radii[0] >= 20 => Some((at.map(|v| v.div_euclid(16) as i32), floor, radii)),
        _ => None,
    };
    let halls: Vec<_> = cracks
        .pieces()
        .filter_map(|(_, piece)| hall(piece))
        .collect();
    // The hall he stands in, so far from its wall that he has the whole of it before him.
    let hall_at = |[x, y, z]: [i32; 3]| {
        halls.iter().find(|([i, k], floor, radii)| {
            let is_in = |off: i32, radius: i32| off.abs() * 3 <= radius * 2;
            is_in(x - i, radii[0]) && is_in(z - k, radii[1]) && (y - floor).abs() <= 3
        })
    };
    let is_there = |at: [i32; 3]| hall_at(at).is_some();
    let ways = mouths.iter().filter_map(|m| way_in(gen, m, &is_there));
    let mut ways: Vec<_> = ways.collect();
    ways.sort_by_key(Vec::len);
    println!(
        "  {} of {} mouths lead to a great hall on foot",
        ways.len(),
        mouths.len()
    );
    for way in ways.iter().take(4) {
        let last = way[way.len() - 1];
        println!(
            "  a way of {} blocks from {:?} to {last:?}",
            way.len(),
            way[0]
        );
        for k in (0..way.len()).step_by(16) {
            let here = eye_near(gen, way[k]);
            let on = |j: usize| eye_near(gen, way[j]);
            let mut ahead = (k + 1..way.len().min(k + 64)).rev();
            if let Some(j) = ahead.find(|&j| sees(gen, here, on(j))) {
                println!("    after {k}, {} on: {}", j - k, view(here, on(j)));
            }
            if k == 16 && sees(gen, here, on(0)) {
                println!("    after {k}, back: {}", view(here, on(0)));
            }
        }
        if let Some(([i, k], floor, _)) = hall_at(last) {
            let middle = [*i, floor + 4, *k].map(f64::from);
            println!("    in the hall: {}", view(eye_near(gen, last), middle));
        }
    }
}

/// The eye that has the most of these mouths in view, up to `far` blocks off, what it
/// looks at, and how many they are.
fn best_eye(
    gen: &WorldGen,
    (mouths, far): (&[Mouth], f64),
    eyes: impl Iterator<Item = [f64; 3]>,
) -> Option<([f64; 3], [f64; 3], usize)> {
    let places: Vec<[f64; 3]> = mouths.iter().map(Mouth::middle).collect();
    let mut best = None;
    let mut most = 0;
    for eye in eyes {
        let near = places.iter().filter(|at| distance(eye, **at) < far);
        let near: Vec<[f64; 3]> = near.copied().collect();
        if near.len() <= most {
            continue;
        }
        let seen = near.into_iter().filter(|&at| sees(gen, eye, at));
        let seen: Vec<[f64; 3]> = seen.collect();
        let toward = |at: [f64; 3]| [0, 1, 2].map(|a| (at[a] - eye[a]) / distance(eye, at));
        for &at in &seen {
            let way = toward(at);
            let is_in_view = |other: &&[f64; 3]| {
                let to = toward(**other);
                (0..3).map(|a| way[a] * to[a]).sum::<f64>() > VIEW
            };
            let count = seen.iter().filter(is_in_view).count();
            if count > most {
                most = count;
                best = Some((eye, at, count));
            }
        }
    }
    best
}

/// The best places to look at the walls of a canyon: on its floor or its slopes, and in
/// the air before them.
fn before_the_walls(gen: &WorldGen, land: &Land, name: &str, mouths: (&[Mouth], f64)) {
    let places = move |step: i32| {
        let along = move |k: i32| (0..land.side / step).map(move |i| [k * step, i * step]);
        let all = (0..land.side / step).flat_map(along);
        all.map(move |[i, j]| [land.min[0] + i, land.min[1] + j])
    };
    let over = move |x: i32, z: i32, up: f64| {
        let top = f64::from(land.top(x, z).expect("in the land") + 1);
        [f64::from(x) + 0.5, top + up, f64::from(z) + 0.5]
    };
    let dry = places(16).filter(|&[x, z]| gen.column(x, z).water_top.is_none());
    let stands = dry.map(|[x, z]| over(x, z, EYE));
    let flights = places(32).flat_map(|[x, z]| (1..8).map(move |k| over(x, z, f64::from(k * 40))));
    let from_ground = best_eye(gen, mouths, stands);
    let from_air = best_eye(gen, mouths, flights);
    for (from, best) in [("ground", from_ground), ("air", from_air)] {
        if let Some((eye, at, count)) = best {
            println!(
                "  {count} {name} in view from the {from}: {}",
                view(eye, at)
            );
        }
    }
}

/// Eyes in the caves under a place: in a gallery, at the door of a room, in a hall, on
/// a ramp and over a shaft.
fn inside(gen: &WorldGen, [x, z]: [i32; 2]) {
    let valley = |square: [i32; 2]| gen.maps().valley_level(square);
    let level = valley([x, z].map(|v| v.div_euclid(VALLEY_SQUARE)));
    let floor = STOREY_BASE + (level - STOREY_BASE).div_euclid(STOREY) * STOREY;
    let (min, max) = (
        [x - 600, floor - 40, z - 600],
        [x + 600, floor + 8, z + 600],
    );
    let cracks = Network::new(gen.maps().seed()).over(&valley, min, max);
    let on_map = |p: [i64; 2]| p.map(|v| v as f64 / 16.0);
    let eye = |[x, z]: [f64; 2], floor: i32| [x, f64::from(floor) + EYE, z];
    let mut seen = [0; 6];
    let mut show = |kind: usize, name: String, eye: [f64; 3], at: [f64; 3]| {
        let [x, y, z] = eye.map(|v| v.floor() as i32);
        let is_in_a_cave = y < gen.surface_height(x, z) && !gen.is_solid(x, y, z);
        if seen[kind] < 6 && is_in_a_cave && sees(gen, eye, at) {
            seen[kind] += 1;
            println!("  {name}: {}", view(eye, at));
        }
    };
    println!("in the caves round {x},{z}, on the storey at {floor} (the valley is at {level})");
    for (_, piece) in cracks.pieces() {
        match *piece {
            Piece::Passage {
                line,
                floors,
                wide,
                high,
                shut,
            } => {
                let long = line.length();
                // Eyes over the floor so many twentieths of the way along it.
                let [from, to] = [3, 11].map(|k| {
                    let at = on_map(line.at(long * k / 20));
                    let [x, z] = at.map(|v| v.floor() as i32);
                    eye(at, piece.rows(x, z, WHOLE).start)
                });
                let (kind, name) = if piece.is_ramp() {
                    (2, "ramp")
                } else {
                    (usize::from(wide >= 7), "gallery")
                };
                let name = format!(
                    "{name} {wide} wide, {high} high, {} long, from {} to {}, shut {shut:?}",
                    long / 16,
                    floors[0],
                    floors[1]
                );
                show(kind, name, from, to);
            }
            Piece::Room {
                at,
                floor,
                radii,
                high,
            } => {
                let [x, z] = on_map(at);
                let reach = f64::from(radii[0]) * 0.8;
                let name = format!("room {radii:?}, {high} high");
                let kind = if radii[0] >= 20 { 3 } else { 4 };
                show(
                    kind,
                    name,
                    eye([x - reach, z], floor),
                    eye([x + reach, z], floor),
                );
            }
            Piece::Shaft { at, floors, radius } => {
                let ([x, z], floor) = (on_map(at), floors[0]);
                let edge = f64::from(radius) + 1.0;
                let down = [x, f64::from(floor) - 3.0, z];
                show(
                    5,
                    format!("shaft {radius}"),
                    eye([x - edge, z], floor),
                    down,
                );
            }
        }
    }
}

/// What the blocks of a node on a steep wall take without the caves and with them. On a
/// shared machine only the one beside the other says something.
fn costs(land: &Land) {
    let blocks = TerrainBlocks {
        oak: None,
        ores: OreSet::EMPTY,
        grass: BlockId(1),
        soil: BlockId(2),
        stone: BlockId(3),
        rock: TerrainBlocks::plain_rock(BlockId(3)),
        ore: TerrainBlocks::plain_rock(BlockId(3)),
        plant: BlockId::AIR,
        water: BlockId(4),
        moving_water: TerrainBlocks::STILL_WATER,
    };
    let steep = |[x, z]: [i32; 2]| {
        let [a, b, c, d] = GROUND_DIRECTIONS.map(|[i, j]| land.top(x + 8 * i, z + 8 * j));
        let fall = |a: Option<i32>, b: Option<i32>| Some((a? - b?).abs());
        fall(a, b).max(fall(c, d)) >= Some(40)
    };
    let places = (0..land.side * land.side / 1_024)
        .map(|k| [k % (land.side / 32), k / (land.side / 32)])
        .map(|at| [0, 1].map(|a| land.min[a] + at[a] * 32 + 16))
        .filter(|&at| steep(at));
    let places: Vec<_> = places.collect();
    let whole = || World::with_seed(DEFAULT_SEED);
    let worlds = [whole(), whole().with_cracks()];
    for level in 0..=3 {
        let node = |&[x, z]: &[i32; 2]| {
            let top = land.top(x, z).expect("a place in the square");
            NodeKey::containing(ChunkCoord::from_block(x, top, z), level)
        };
        let nodes: BTreeSet<NodeKey> = places.iter().map(node).collect();
        let nodes: Vec<NodeKey> = nodes.into_iter().take(400).collect();
        let mut took = [Duration::ZERO; 2];
        for (world, took) in worlds.iter().zip(&mut took) {
            nodes.iter().for_each(|&node| world.prepare_node(node));
            for &node in &nodes {
                let at = Instant::now();
                std::hint::black_box(world.snapshot().tiled_for(node).node_at(node, blocks));
                *took += at.elapsed();
            }
        }
        let [without, with] = took.map(|t| t.as_secs_f64() * 1e6 / nodes.len() as f64);
        println!(
            "  level {level}, {} nodes on a wall: {without:.0} us each, {with:.0} with the caves",
            nodes.len()
        );
    }
}

fn main() {
    let gen = WorldGen::new(DEFAULT_SEED).with_cracks();
    let l = eyes::resolve(&gen);
    let gate = [
        ("valley", [l.valley.x, l.valley.z]),
        ("pass", [l.pass.x, l.pass.z]),
        ("peak", [l.peak.x, l.peak.z]),
        ("flight", [0, 0]),
    ];
    for (name, at) in gate {
        let (land, open) = openings(&gen, at, 1_024);
        let all = count(name, &land, &open);
        let (tall, _) = tall_and_slits(all);
        views(&gen, name, &those(&tall, |_| true), [6, 40]);
    }
    let (land, open) = openings(&gen, CANYON, 2_048);
    let all = count("canyon", &land, &open);
    let mut wall = 0.0;
    for k in 0..16 {
        let floor = STOREY_BASE + STOREY * k;
        let long = land.contour(floor + 1);
        let here = |m: &&Mouth| (floor..floor + STOREY).contains(&m.floor());
        let there = all.iter().filter(here).count();
        if long > 500.0 {
            println!(
                "  storey {floor}: {there} mouths, {:.1} km of wall",
                long / 1_000.0
            );
        }
        wall = f64::max(wall, long / 1_000.0);
    }
    println!(
        "  {:.2} mouths for a kilometre of wall ({wall:.1} km)",
        all.len() as f64 / wall
    );
    let (tall, slits) = tall_and_slits(all);
    let on_foot = those(&tall, |m| m.floor() - m.ground <= 2);
    views(&gen, "level with the ground", &on_foot, [22, 40]);
    ways_to_a_hall(&gen, &land, &on_foot);
    let is_in_a_wall = |m: &Mouth| m.floor() - m.ground > 8;
    views(&gen, "in the wall", &those(&tall, is_in_a_wall), [8, 40]);
    let is_thin = |m: &Mouth| m.blocks.values().all(|&over| over < 8);
    views(
        &gen,
        "that a roof of eight would shut",
        &those(&tall, is_thin),
        [6, 24],
    );
    costs(&land);
    before_the_walls(&gen, &land, "mouths", (&tall, DRAWN));
    before_the_walls(&gen, &land, "slits one block high", (&slits, 50.0));
    inside(&gen, gate[0].1);
}
