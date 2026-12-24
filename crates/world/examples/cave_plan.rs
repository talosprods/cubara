//! The caves of the cracks as pictures and in numbers (`docs/CAVES.md` §5, §7 and
//! §11, set 1): how they lie under the game's own land, before any of them is in it.
//!
//! ```text
//! cargo run --release -p cubara-world --example cave_plan -- <folder>
//! ```
//!
//! For four chances of a gallery, for cells of three sizes and for a grid that runs
//! along the map's axes, it writes two pictures into the folder, one pixel a block:
//!
//! - `plan-*.ppm`: the land round the gate's valley from above, 2,048 blocks square,
//!   north up, and on it the storey at the height of the valley's floor. A ramp
//!   fades as it leaves the storey; a shaft down is a black dot;
//! - `section-*.ppm`: an upright cut from that valley through the highest hill
//!   beside it, every storey. What lies in 64 blocks of depth is seen in it.
//!
//! What one can walk through without digging has one colour, the same in both; a cave
//! of less than 150 blocks is grey. To standard output go the numbers of §5, from
//! the 16 km² round each of the gate's four eyes, and what the work costs (§7).

use std::collections::BTreeMap;
use std::hint::black_box;
use std::path::Path;
use std::time::Instant;

use cubara_world::cracks::{
    Cracks, Line, Network, Piece, Place, Reach, CELL, GALLERY_CHANCE, WHOLE,
};
use cubara_world::eyes;
use cubara_world::map::maps::VALLEY_SQUARE;
use cubara_world::{WorldGen, DEFAULT_SEED};

/// Rock over a cave, at the least (§4.6).
const ROOF: i32 = 8;
/// Half the side of the land round an eye that is counted.
const HALF: i32 = 2_048;
/// The least length of a cave that gets a colour of its own.
const LONE: f64 = 150.0;
const GREY: [u8; 3] = [125, 122, 118];
const COLOURS: [[u8; 3]; 12] = [
    [186, 32, 38],
    [28, 84, 168],
    [18, 122, 82],
    [138, 54, 152],
    [204, 98, 12],
    [0, 122, 148],
    [198, 38, 116],
    [104, 74, 34],
    [92, 60, 200],
    [96, 112, 18],
    [226, 142, 0],
    [60, 60, 72],
];

/// A name for the pictures, how many blocks wide the cells of the grid are, whether
/// the grid is turned to the angle the caves have, and the chance of a gallery.
const KINDS: [(&str, i64, bool, i32); 7] = [
    ("chance-025", 64, true, 64),
    ("chance-030", 64, true, 77),
    ("chance-034", 64, true, GALLERY_CHANCE),
    ("chance-035", 64, true, 90),
    ("cell-048", 48, true, GALLERY_CHANCE),
    ("cell-096", 96, true, GALLERY_CHANCE),
    ("not-turned", 64, false, GALLERY_CHANCE),
];

/// The ground of a rectangle, asked once every `step` blocks: the surface block and
/// the water over it.
struct Land {
    min: [i32; 2],
    step: i32,
    size: [i32; 2],
    columns: Vec<(i32, Option<i32>)>,
}

impl Land {
    fn over(gen: &WorldGen, min: [i32; 2], blocks: [i32; 2], step: i32) -> Self {
        const TILE: i32 = 256;
        let size = blocks.map(|v| v / step);
        let mut columns = vec![(0, None); (size[0] * size[1]) as usize];
        let per_tile = TILE / step;
        for tz in (0..size[1]).step_by(per_tile as usize) {
            for tx in (0..size[0]).step_by(per_tile as usize) {
                let corner = [min[0] + tx * step, min[1] + tz * step];
                let tile = gen.tiled(corner, corner.map(|v| v + TILE - 1));
                for j in tz..(tz + per_tile).min(size[1]) {
                    for i in tx..(tx + per_tile).min(size[0]) {
                        let column = tile.column(min[0] + i * step, min[1] + j * step);
                        columns[(j * size[0] + i) as usize] = (column.surface, column.water_top);
                    }
                }
            }
        }
        Self {
            min,
            step,
            size,
            columns,
        }
    }

    /// The column at a block, or the nearest one that was asked.
    fn at(&self, block: [i32; 2]) -> (i32, Option<i32>) {
        let [i, j] = [0, 1].map(|a| {
            let k = (block[a] - self.min[a] + self.step / 2).div_euclid(self.step);
            k.clamp(0, self.size[a] - 1)
        });
        self.columns[(j * self.size[0] + i) as usize]
    }
}

/// A place of the map as a block.
fn block(at: Place) -> [i32; 2] {
    at.map(|v| v.div_euclid(16) as i32)
}

/// A stretch of passage under the land: the cave it belongs to, its length, and how
/// far its floor lies over the valley's level.
struct Stretch {
    cave: usize,
    long: f64,
    over: i32,
}

/// The pieces of an area, joined into caves: what one can walk through without
/// digging.
struct Caves {
    cracks: Cracks,
    /// The nodes with a passage, by place and floor, and one more for each stretch
    /// that the land cuts off at both ends.
    nodes: BTreeMap<[i64; 3], usize>,
    parent: Vec<usize>,
    /// Of a cave's first node: its blocks of passage, and its passages less its nodes
    /// (0 and more: it has a loop).
    long: Vec<f64>,
    loops: Vec<i32>,
    /// How many passages end at a node.
    ends: Vec<usize>,
    stretches: Vec<Stretch>,
    /// All passage, whatever land lies over it, by how far over the valley.
    drawn: Vec<(i32, f64)>,
}

impl Caves {
    /// The caves of a box. A shaft joins two storeys for who falls: with `shafts`
    /// it does here too.
    fn of(
        net: &Network,
        valley: &dyn Fn([i32; 2]) -> i32,
        land: &Land,
        [min, max]: [[i32; 3]; 2],
        shafts: bool,
    ) -> Self {
        let mut caves = Self {
            cracks: net.over(valley, min, max),
            nodes: BTreeMap::new(),
            parent: Vec::new(),
            long: Vec::new(),
            loops: Vec::new(),
            ends: Vec::new(),
            stretches: Vec::new(),
            drawn: Vec::new(),
        };
        for (_, piece) in caves.cracks.clone().pieces() {
            match *piece {
                Piece::Gallery { line, floor, .. } => caves.lay(&line, [floor; 2], land, valley),
                Piece::Ramp { line, floors } => caves.lay(&line, floors, land, valley),
                Piece::Shaft { at, floor, .. } if shafts => {
                    let ends = [floor, floor - 32].map(|floor| caves.node(at, floor));
                    caves.join(ends[0], ends[1]);
                }
                _ => {}
            }
        }
        caves
    }

    fn add(&mut self) -> usize {
        let id = self.parent.len();
        self.parent.push(id);
        self.long.push(0.0);
        self.loops.push(-1);
        self.ends.push(0);
        id
    }

    fn node(&mut self, at: Place, floor: i32) -> usize {
        let key = [at[0], at[1], floor.into()];
        if let Some(&id) = self.nodes.get(&key) {
            return id;
        }
        let id = self.add();
        self.nodes.insert(key, id);
        id
    }

    fn cave(&self, mut id: usize) -> usize {
        while self.parent[id] != id {
            id = self.parent[id];
        }
        id
    }

    fn join(&mut self, a: usize, b: usize) {
        let (a, b) = (self.cave(a), self.cave(b));
        self.loops[a] += 1;
        if a != b {
            // The larger one takes the other in, so that no way up gets long.
            let (a, b) = if self.long[a] < self.long[b] {
                (b, a)
            } else {
                (a, b)
            };
            self.parent[b] = a;
            self.long[a] += self.long[b];
            self.loops[a] += self.loops[b];
        }
    }

    /// Lays a passage under the land: each stretch of it that has its roof.
    fn lay(
        &mut self,
        line: &Line,
        floors: [i32; 2],
        land: &Land,
        valley: &dyn Fn([i32; 2]) -> i32,
    ) {
        let blocks = line.length() as f64 / 16.0;
        let steps = (blocks / 4.0) as i64;
        let each = blocks / (steps + 1) as f64;
        let middle = block(line.at(line.length() / 2)).map(|v| v.div_euclid(VALLEY_SQUARE));
        let over = floors[0].max(floors[1]) - valley(middle);
        self.drawn.push((over, blocks));
        let ends = [
            self.node(line.points[0], floors[0]),
            self.node(line.points[3], floors[1]),
        ];
        let mut here = None;
        for k in 0..=steps {
            let at = block(line.at(line.length() * k / steps));
            let floor = floors[0] + ((floors[1] - floors[0]) as i64 * k / steps) as i32;
            if floor + 1 > land.at(at).0 - ROOF {
                here = None;
                continue;
            }
            if here.is_none() {
                let id = if k == 0 {
                    self.ends[ends[0]] += 1;
                    ends[0]
                } else {
                    self.add()
                };
                self.stretches.push(Stretch {
                    cave: id,
                    long: 0.0,
                    over,
                });
                here = Some(id);
            }
            if let (Some(id), Some(stretch)) = (here, self.stretches.last_mut()) {
                stretch.long += each;
                let cave = self.cave(id);
                self.long[cave] += each;
            }
        }
        if let Some(id) = here {
            self.ends[ends[1]] += 1;
            self.join(id, ends[1]);
        }
    }

    /// The colours of the caves, the largest first.
    fn colours(&self) -> BTreeMap<usize, [u8; 3]> {
        let mut caves: Vec<usize> = (0..self.parent.len())
            .filter(|&id| self.parent[id] == id && self.long[id] >= LONE)
            .collect();
        caves.sort_by(|&a, &b| self.long[b].total_cmp(&self.long[a]).then(a.cmp(&b)));
        let colour = |(k, id): (usize, usize)| (id, COLOURS[k % COLOURS.len()]);
        caves.into_iter().enumerate().map(colour).collect()
    }

    /// The cave a piece belongs to at a column: that of its nearer end.
    fn cave_at(&self, piece: &Piece, [x, z]: [i32; 2]) -> Option<usize> {
        let near = |a: Place, b: Place| {
            let off = |p: Place| {
                let [px, pz] = block(p);
                i64::from(px - x).pow(2) + i64::from(pz - z).pow(2)
            };
            off(a) <= off(b)
        };
        let (at, floor) = match *piece {
            Piece::Gallery { line, floor, .. } => {
                let [a, .., b] = line.points;
                (if near(a, b) { a } else { b }, floor)
            }
            Piece::Ramp { line, floors } => {
                let [a, .., b] = line.points;
                if near(a, b) {
                    (a, floors[0])
                } else {
                    (b, floors[1])
                }
            }
            Piece::Room { at, floor, .. } | Piece::Shaft { at, floor, .. } => (at, floor),
        };
        let id = self.nodes.get(&[at[0], at[1], floor.into()])?;
        Some(self.cave(*id))
    }
}

/// A picture, in bytes a pixel.
struct Picture {
    wide: i32,
    high: i32,
    pixels: Vec<[f64; 3]>,
}

impl Picture {
    fn new(wide: i32, high: i32) -> Self {
        let pixels = vec![[255.0; 3]; (wide * high) as usize];
        Self { wide, high, pixels }
    }

    /// Lays a colour over a pixel; one outside the picture is left alone.
    fn lay(&mut self, x: i32, y: i32, colour: [f64; 3], share: f64) {
        if (0..self.wide).contains(&x) && (0..self.high).contains(&y) {
            let pixel = &mut self.pixels[(y * self.wide + x) as usize];
            for (p, c) in pixel.iter_mut().zip(colour) {
                *p += (c - *p) * share;
            }
        }
    }

    fn write(&self, file: &Path) {
        let mut out = format!("P6\n{} {}\n255\n", self.wide, self.high).into_bytes();
        out.extend(self.pixels.iter().flatten().map(|v| v.round() as u8));
        std::fs::write(file, out).expect("write the picture");
    }
}

/// The land from above: its height as a pale tint, its slopes as a shade.
fn map_of(land: &Land) -> Picture {
    let [wide, high] = land.size;
    let mut picture = Picture::new(wide, high);
    let heights = land.columns.iter().map(|c| c.0);
    let low = heights.clone().min().unwrap_or(0);
    let high_land = heights.max().unwrap_or(1).max(low + 1);
    for j in 0..high {
        for i in 0..wide {
            let height =
                |di: i32, dj: i32| land.at([land.min[0] + i + di, land.min[1] + j + dj]).0 as f64;
            let (surface, water) = land.at([land.min[0] + i, land.min[1] + j]);
            let rise = f64::from(surface - low) / f64::from(high_land - low);
            let slope = height(-4, 0) - height(4, 0) + height(0, -4) - height(0, 4);
            let shade = (1.0 + slope / 90.0).clamp(0.82, 1.06);
            let base = if water.is_some() {
                [186.0, 208.0, 228.0]
            } else {
                [
                    226.0 + 18.0 * rise,
                    226.0 + 14.0 * rise,
                    206.0 + 30.0 * rise,
                ]
            };
            picture.lay(i, j, base.map(|c| (c * shade).min(255.0)), 1.0);
        }
    }
    picture
}

/// The caves of one storey on the land.
fn plan(land: &Land, caves: &Caves, floor: i32) -> Picture {
    let mut picture = map_of(land);
    let colours = caves.colours();
    // The level pieces first, then what leaves the storey.
    for pass in 0..3 {
        for (reach, piece) in caves.cracks.pieces() {
            let (on, level) = match *piece {
                Piece::Gallery { floor, .. } | Piece::Room { floor, .. } => (0, floor),
                // One that goes down from here, or one that comes down to here.
                Piece::Ramp { floors, .. } if floors.contains(&floor) => (1, floor),
                Piece::Ramp { floors, .. } => (1, floors[0]),
                Piece::Shaft { floor, .. } => (2, floor),
            };
            if on != pass || level != floor {
                continue;
            }
            for z in reach.min[2].max(land.min[1])..=reach.max[2].min(land.min[1] + land.size[1]) {
                for x in reach.min[0]..=reach.max[0] {
                    let rows = piece.rows(x, z, WHOLE);
                    let foot = match piece {
                        Piece::Shaft { .. } => floor,
                        _ => rows.start,
                    };
                    if rows.is_empty() || foot + 1 > land.at([x, z]).0 - ROOF {
                        continue;
                    }
                    let cave = caves.cave_at(piece, [x, z]);
                    let colour = cave.and_then(|id| colours.get(&id)).unwrap_or(&GREY);
                    let share = match piece {
                        Piece::Ramp { .. } => 1.0 - f64::from((rows.start - floor).abs()) / 40.0,
                        _ => 1.0,
                    };
                    let colour = match piece {
                        // The well itself, not the rim round it.
                        Piece::Shaft { .. } if rows.start == floor => continue,
                        Piece::Shaft { .. } => [0; 3],
                        _ => *colour,
                    };
                    let [i, j] = [x - land.min[0], z - land.min[1]];
                    picture.lay(i, j, colour.map(f64::from), share);
                }
            }
        }
    }
    picture
}

/// An upright cut: along one axis from a block on, `long` blocks, `DEPTH` deep.
struct Cut {
    axis: usize,
    from: [i32; 2],
    long: i32,
    low: i32,
    high: i32,
}

impl Cut {
    const DEPTH: i32 = 64;

    fn column(&self, along: i32, across: i32) -> [i32; 2] {
        let mut at = self.from;
        at[self.axis] += along;
        at[1 - self.axis] += across;
        at
    }

    fn draw(&self, land: &Land, caves: &Caves) -> Picture {
        let mut picture = Picture::new(self.long, self.high - self.low);
        let colours = caves.colours();
        let (sky, rock) = ([232.0, 240.0, 246.0], [214.0, 206.0, 190.0]);
        for i in 0..self.long {
            let depths = (0..Self::DEPTH).map(|k| land.at(self.column(i, k)));
            let depths: Vec<_> = depths.collect();
            let (middle, water) = depths[Self::DEPTH as usize / 2];
            for y in self.low..self.high {
                let row = self.high - 1 - y;
                // Land before and behind the middle shows as a paler rock.
                let behind = depths.iter().filter(|c| c.0 >= y).count() as f64;
                let share = if y <= middle {
                    1.0
                } else {
                    0.45 * behind / f64::from(Self::DEPTH)
                };
                picture.lay(i, row, sky, 1.0);
                if water.is_some_and(|top| middle < y && y <= top) {
                    picture.lay(i, row, [150.0, 186.0, 218.0], 1.0);
                } else {
                    picture.lay(i, row, rock, share);
                }
            }
            picture.lay(i, self.high - 1 - middle, [92.0, 84.0, 66.0], 1.0);
        }
        let last = self.column(self.long - 1, Self::DEPTH - 1);
        for (reach, piece) in caves.cracks.pieces() {
            for z in reach.min[2].max(self.from[1])..=reach.max[2].min(last[1]) {
                for x in reach.min[0].max(self.from[0])..=reach.max[0].min(last[0]) {
                    let roof = land.at([x, z]).0 - ROOF;
                    let cave = caves.cave_at(piece, [x, z]);
                    let colour = cave.and_then(|id| colours.get(&id)).unwrap_or(&GREY);
                    let along = [x, z][self.axis] - self.from[self.axis];
                    for y in piece.rows(x, z, WHOLE).filter(|&y| y <= roof) {
                        let row = self.high - 1 - y;
                        picture.lay(along, row, colour.map(f64::from), 0.6);
                    }
                }
            }
        }
        picture
    }
}

/// The length of cave under which so much of all passage lies, a quarter to nine
/// tenths, and the longest.
fn lengths(caves: &[Caves], is_in: &dyn Fn(i32) -> bool) -> String {
    let mut all: Vec<(f64, f64)> = Vec::new();
    for c in caves {
        let of = c.stretches.iter().filter(|s| is_in(s.over));
        all.extend(of.map(|s| (c.long[c.cave(s.cave)], s.long)));
    }
    all.sort_by(|a, b| a.0.total_cmp(&b.0));
    let sum: f64 = all.iter().map(|a| a.1).sum();
    let mut out = Vec::new();
    for part in [0.25, 0.5, 0.75, 0.9] {
        let mut seen = 0.0;
        let at = all.iter().find(|a| {
            seen += a.1;
            seen >= part * sum
        });
        out.push(format!("{:.0}", at.map_or(0.0, |a| a.0)));
    }
    out.push(format!("{:.0}", all.last().map_or(0.0, |a| a.0)));
    out.join(" / ")
}

/// The numbers of §5 for one kind of network, from the land round the four eyes.
fn count(name: &str, valley: &dyn Fn([i32; 2]) -> i32, on_foot: &[Caves], with_shafts: &[Caves]) {
    let area = on_foot.len() as f64 * (f64::from(HALF) * 2.0 / 1000.0).powi(2);
    let km = |of: &dyn Fn(i32) -> bool, laid: bool| {
        let sum = |c: &Caves| -> f64 {
            if laid {
                let all = c.stretches.iter().filter(|s| of(s.over));
                all.map(|s| s.long).sum()
            } else {
                c.drawn.iter().filter(|d| of(d.0)).map(|d| d.1).sum()
            }
        };
        on_foot.iter().map(sum).sum::<f64>() / 1000.0 / area
    };
    println!("\n{name}");
    for from in [48, 16, -16, -48] {
        let is_in = move |over: i32| (from..from + 32).contains(&over);
        let (all, under) = (km(&is_in, false), km(&is_in, true));
        println!("  floors {from} to {} over the valley: {under:.1} km of passage a km2 under the land ({all:.1} drawn)", from + 32);
    }
    let is_main = |over: i32| over >= -48;
    let is_deep = |over: i32| over < -48;
    println!(
        "  in the deep, all storeys: {:.1} km a km2",
        km(&is_deep, true)
    );
    println!("  main levels, a cave's length at 25 / 50 / 75 / 90% of all passage and the longest, on foot: {}", lengths(on_foot, &is_main));
    println!(
        "  the same where a shaft joins two storeys: {}",
        lengths(with_shafts, &is_main)
    );
    println!("  the deep, on foot: {}", lengths(on_foot, &is_deep));
    let mut ends = [0usize; 5];
    let (mut looped, mut all) = (0.0, 0.0);
    let (mut halls, mut rooms, mut shafts) = (0, 0, 0);
    for c in on_foot {
        for (at, &n) in &c.nodes {
            let square = block([at[0], at[1]]).map(|v| v.div_euclid(VALLEY_SQUARE));
            if is_main(at[2] as i32 - valley(square)) {
                ends[c.ends[n]] += 1;
            }
        }
        for s in c.stretches.iter().filter(|s| is_main(s.over)) {
            all += s.long;
            if c.loops[c.cave(s.cave)] >= 0 {
                looped += s.long;
            }
        }
        for (_, piece) in c.cracks.pieces() {
            match piece {
                Piece::Room { radii, .. } if radii[0] >= 20 => halls += 1,
                Piece::Room { .. } => rooms += 1,
                Piece::Shaft { .. } => shafts += 1,
                _ => {}
            }
        }
    }
    let nodes: usize = ends[1..].iter().sum();
    let share = |n: usize| 100.0 * n as f64 / nodes as f64;
    println!(
        "  of the main levels' nodes with a passage {:.0}% are dead ends, {:.0}% lead on, at {:.0}% three or four ways meet; {:.0}% of their passage lies in a cave with a loop",
        share(ends[1]),
        share(ends[2]),
        share(ends[3] + ends[4]),
        100.0 * looped / all
    );
    println!(
        "  drawn a km2, whatever land lies over them: {:.1} rooms, {:.2} great halls, {:.1} shafts",
        f64::from(rooms) / area,
        f64::from(halls) / area,
        f64::from(shafts) / area
    );
}

fn median(v: &mut [f64]) -> f64 {
    v.sort_by(f64::total_cmp);
    v.get(v.len() / 2).copied().unwrap_or(0.0)
}

/// What the work costs (§7), for 1,000 chunks at the heights of the main levels
/// round the four eyes.
fn cost(gen: &WorldGen, eyes: &[(&str, [i32; 2])]) {
    let maps = gen.maps();
    let net = Network::new(maps.seed());
    let valley = |square: [i32; 2]| maps.valley_level(square);
    let level = |at: [i32; 2]| valley(at.map(|v| v.div_euclid(VALLEY_SQUARE)));
    let chunks: Vec<[i32; 3]> = (0..1_000)
        .map(|i| {
            let (_, eye) = eyes[i as usize % eyes.len()];
            // Places spread over the 1,024 blocks round the eye by two odd strides.
            let [x, z] = [
                eye[0] - 512 + i * 389 % 1_024,
                eye[1] - 512 + i * 683 % 1_024,
            ];
            let y = level([x, z]) - 48 + i * 37 % 144;
            [x, y, z].map(|v| v & !15)
        })
        .collect();
    let over = |[x, y, z]: [i32; 3], last: i32| {
        let start = Instant::now();
        let found = black_box(net.over(&valley, [x, y, z], [x + last, y + last, z + last]));
        (start.elapsed().as_secs_f64() * 1e6, found)
    };
    let (mut none, mut some, mut filled, mut lone) = (vec![], vec![], vec![], vec![]);
    for _ in 0..5 {
        for &chunk in &chunks {
            let (took, found) = over(chunk, 15);
            lone.push(over(chunk.map(|v| v + 8), 0).0);
            if found.is_empty() {
                none.push(took);
                continue;
            }
            some.push(took);
            let start = Instant::now();
            black_box(found.carve(
                Reach {
                    min: chunk,
                    max: chunk.map(|v| v + 15),
                },
                &|_| WHOLE,
            ));
            filled.push(start.elapsed().as_secs_f64() * 1e6);
        }
    }
    let share = some.len() as f64 / (some.len() + none.len()) as f64;
    let mean = none.iter().chain(&some).chain(&filled).sum::<f64>() / (5.0 * chunks.len() as f64);
    println!("\ncost, 1,000 chunks of the main levels round the four eyes (medians; budgets of docs/CAVES.md, section 7):");
    println!(
        "  {:.0}% of the chunks have a piece in reach",
        100.0 * share
    );
    println!(
        "  the pieces of a chunk without any: {:.2} us (1)",
        median(&mut none)
    );
    println!(
        "  the pieces of a chunk with some: {:.2} us, and its 4,096 blocks: {:.1} us (15 together)",
        median(&mut some),
        median(&mut filled)
    );
    println!("  the mean chunk: {mean:.2} us (4)");
    println!(
        "  the pieces of one block asked alone: {:.2} us",
        median(&mut lone)
    );
    let [x, _, z] = chunks[0];
    let mut deep: Vec<f64> = (0..1_000)
        .map(|k| over([x, -20_000 - k, z], 15).0)
        .collect();
    println!("  a chunk 20,000 blocks down: {:.2} us", median(&mut deep));
    let start = Instant::now();
    for &[x, _, z] in &chunks {
        black_box(level([x, z]));
    }
    println!(
        "  the valley's level of a square: {:.2} us (1)",
        start.elapsed().as_secs_f64() * 1e3
    );
}

fn main() {
    let folder = std::env::args().nth(1).expect("a folder for the pictures");
    let folder = Path::new(&folder);
    std::fs::create_dir_all(folder).expect("make the folder");
    let gen = WorldGen::new(DEFAULT_SEED);
    let maps = gen.maps();
    let valley = |square: [i32; 2]| maps.valley_level(square);
    let l = eyes::resolve(&gen);
    let eyes = [
        ("valley", [l.valley.x, l.valley.z]),
        ("pass", [l.pass.x, l.pass.z]),
        ("peak", [l.peak.x, l.peak.z]),
        ("flight", [0, 0]),
    ];
    let lands: Vec<Land> = eyes
        .iter()
        .map(|(name, [x, z])| {
            let min = [x - HALF, z - HALF];
            let square = [x, z].map(|v| v.div_euclid(VALLEY_SQUARE));
            let level = valley(square);
            let surface = gen.surface_height(*x, *z);
            println!("the {name}'s eye: {x} {z}, ground at {surface}, valley's level {level}");
            Land::over(&gen, min, [2 * HALF; 2], 4)
        })
        .collect();

    // The plan and the cut, on the valley's land.
    let (_, [x, z]) = eyes[0];
    let near = Land::over(&gen, [x - 1_024, z - 1_024], [2_048; 2], 1);
    let level = valley([x, z].map(|v| v.div_euclid(VALLEY_SQUARE)));
    let floor = 8 + 32 * (level - 8 + 16).div_euclid(32);
    let long = 1_408;
    let hill = |axis: usize, way: i32| {
        let heights = (256..1_000).map(|k| {
            let mut at = [x, z];
            at[axis] += way * k;
            near.at(at).0
        });
        heights.max().unwrap_or(0)
    };
    let ways = [(0, 1), (0, -1), (1, 1), (1, -1)];
    let (axis, way) = ways.into_iter().max_by_key(|&(a, w)| hill(a, w)).unwrap();
    let mut from = [x, z];
    from[axis] -= if way > 0 { 384 } else { long - 384 };
    from[1 - axis] -= Cut::DEPTH / 2;
    let mut size = [Cut::DEPTH; 2];
    size[axis] = long;
    let slab = Land::over(&gen, from, size, 1);
    let cut = Cut {
        axis,
        from,
        long,
        low: level - 352,
        high: slab.columns.iter().map(|c| c.0).max().unwrap_or(level) + 25,
    };
    println!("the plan: the storey with its floor at {floor}; the cut: {long} blocks from {from:?} along axis {axis}");

    for (name, wide, turned, galleries) in KINDS {
        let cell = if turned {
            CELL.map(|v| v * wide / 64)
        } else {
            [wide * 16, 0]
        };
        let net = Network::with(maps.seed(), cell, galleries);
        let round = |shafts: bool| -> Vec<Caves> {
            let of = |(land, (_, [x, z])): (&Land, &(&str, [i32; 2]))| {
                let min = [x - HALF, -700, z - HALF];
                let max = [x + HALF - 1, 1_500, z + HALF - 1];
                Caves::of(&net, &valley, land, [min, max], shafts)
            };
            lands.iter().zip(&eyes).map(of).collect()
        };
        let on_foot = round(false);
        plan(&near, &on_foot[0], floor).write(&folder.join(format!("plan-{name}.ppm")));
        cut.draw(&slab, &on_foot[0])
            .write(&folder.join(format!("section-{name}.ppm")));
        count(name, &valley, &on_foot, &round(true));
    }
    cost(&gen, &eyes);
}
