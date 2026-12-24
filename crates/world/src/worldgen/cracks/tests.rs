//! The properties of the network of cracks (`docs/CAVES.md` §4, step 1). Each has
//! been seen to fail with the code it guards broken on purpose; the pull request
//! lists what was injected and what caught it.

use std::cell::Cell;
use std::collections::BTreeSet;

use super::*;
use crate::worldgen::map::hashing::ASKED;

/// A land whose valleys lie at another height in every square.
fn valleys([x, z]: [i32; 2]) -> i32 {
    20 + (hash(5, x.into(), z.into()) % 180) as i32
}

/// A land with its valleys at one height. Its main levels are the storeys 0 to 3,
/// whose floors lie at 8, 40, 72 and 104, three blocks more or less.
fn plain(_: [i32; 2]) -> i32 {
    50
}

/// The blocks from `min`, so many along each side.
fn blocks(min: [i32; 3], size: [i32; 3]) -> Reach {
    let max = [0, 1, 2].map(|a| min[a] + size[a] - 1);
    Reach { min, max }
}

/// A place in a box, as a hash says.
fn within(b: &Reach, h: u64) -> [i32; 3] {
    [0, 1, 2].map(|a| {
        let size = i64::from(b.max[a] - b.min[a] + 1);
        b.min[a] + one_of(h, a as u32, size) as i32
    })
}

/// The storey a floor belongs to.
fn storey_of(floor: i32) -> i32 {
    (floor - STOREY_BASE + STOREY / 2).div_euclid(STOREY)
}

fn line_of(net: &Network, crack: Crack) -> Line {
    Line::new(net.points(crack))
}

/// The column a place lies in.
fn column(at: Place) -> [i32; 2] {
    at.map(|v| v.div_euclid(BLOCK) as i32)
}

/// Whether a block is air.
type Hollow<'a> = &'a dyn Fn([i32; 3]) -> bool;

/// **Where a person can go on foot**, by the row his feet are in: over rock, through
/// two rows of air, one block at a time to the four sides, and up or down by one
/// row at most, which takes a third row over the lower of the two.
fn on_foot(hollow: Hollow, from: [i32; 3], area: &Reach) -> BTreeSet<[i32; 3]> {
    let stands =
        |[x, y, z]: [i32; 3]| !hollow([x, y - 1, z]) && hollow([x, y, z]) && hollow([x, y + 1, z]);
    let mut seen = BTreeSet::new();
    let mut next = vec![from];
    while let Some([x, y, z]) = next.pop() {
        if !area.holds([x, y, z]) || !stands([x, y, z]) || !seen.insert([x, y, z]) {
            continue;
        }
        for [x1, z1] in [[x - 1, z], [x + 1, z], [x, z - 1], [x, z + 1]] {
            next.push([x1, y, z1]);
            if hollow([x, y + 2, z]) {
                next.push([x1, y + 1, z1]);
            }
            if hollow([x1, y + 1, z1]) {
                next.push([x1, y - 1, z1]);
            }
        }
    }
    seen
}

/// Whether a piece takes a block of an area.
fn has_a_block_in((reach, piece): &(Reach, Piece), area: &Reach) -> bool {
    let columns = [0, 2].map(|a| {
        let first = reach.min[a].max(area.min[a]);
        first..=reach.max[a].min(area.max[a])
    });
    let [xs, mut zs] = columns;
    zs.any(|z| {
        xs.clone().any(|x| {
            let rows = piece.rows(x, z, WHOLE);
            !rows.is_empty() && rows.start <= area.max[1] && area.min[1] < rows.end
        })
    })
}

/// **One network from every question**: an area finds what a far larger one has of
/// it, in the same order, and all of it that has a block in the area. A chunk, a
/// node, a lone block and a slab, at the origin, at the world's edge, high up and
/// deep down.
#[test]
fn cracks_are_the_same_from_any_area() {
    let mut met = [0; 4];
    for (seed, middle) in [
        (1, [0, 40, 0]),
        (2, [-5_000, 90, 70_000]),
        (3, [30_000_000, 60, -30_000_000]),
        (4, [700, -150, -900]),
    ] {
        let net = Network::new(seed);
        let whole = blocks(middle.map(|v| v - 400), [800; 3]);
        let all = net.over(&valleys, whole.min, whole.max);
        assert!(all.0.len() > 500, "{} pieces round {middle:?}", all.0.len());
        for i in 0..1_200 {
            let h = hash(seed, i, 7);
            // A block that a piece can reach, and the area it lies in.
            let (reach, _) = &all.0[one_of(h, 3, all.0.len() as i64) as usize];
            let block = within(reach, h);
            let kind = i as usize % 4;
            let area = match kind {
                0 => blocks(block, [1; 3]),
                1 => blocks(block.map(|v| v & !15), [16; 3]),
                2 => blocks(block.map(|v| v & !63), [64; 3]),
                _ => blocks(block, [130, 1, 3]),
            };
            if (0..3).any(|a| area.min[a] < whole.min[a] || area.max[a] > whole.max[a]) {
                continue;
            }
            let got = net.over(&valleys, area.min, area.max);
            let mut next = got.pieces().peekable();
            for piece in all.pieces().filter(|p| p.0.meets(&area)) {
                if next.next_if_eq(&piece).is_none() {
                    // Left out: only its box meets the area.
                    assert!(!has_a_block_in(piece, &area), "{area:?} misses {piece:?}");
                } else if has_a_block_in(piece, &area) {
                    met[kind] += 1;
                }
            }
            assert_eq!(next.next(), None, "seed {seed}, {area:?}");
        }
    }
    assert!(met.iter().all(|&n| n > 300), "pieces met: {met:?}");
}

/// **A piece keeps to the cells round its nodes**, so no area need ask others: a
/// passage to the cells of its two nodes, a room or a shaft to its node's own, and a
/// great hall to that and the eight round it. In height it keeps to its own storey
/// and the one under it. So in a grid of any size, however it is turned.
#[test]
fn no_piece_leaves_the_cells_round_its_nodes() {
    let mut seen = [0; 5];
    let cells = [[48, 0], [64, 0], [96, 0], [-20, 61]].map(|cell| cell.map(|v| v * BLOCK));
    for (k, cell) in cells.into_iter().chain([CELL]).enumerate() {
        let plan = Plan {
            cell,
            ..Plan::CHOSEN
        };
        let net = Network::with(k as u64, plan);
        let all = net.over(&plain, [-2_000, -300, -2_000], [2_000, 200, 2_000]);
        for (i, (reach, piece)) in all.pieces().enumerate() {
            let (kind, nodes, floor, round) = match *piece {
                Piece::Passage {
                    line,
                    floors: [a, b],
                    ..
                } => {
                    let nodes = [line.points[0], line.points[3]];
                    (usize::from(piece.is_ramp()), nodes, a.max(b), 0)
                }
                Piece::Room {
                    at, floor, radii, ..
                } if radii[0] < HALL[0][0] => (2, [at; 2], floor, 0),
                Piece::Room { at, floor, .. } => (3, [at; 2], floor, 1),
                Piece::Shaft { at, floors, .. } => (4, [at; 2], floors[0], 0),
            };
            let [low, high] = [reach.min[1], reach.max[1]];
            assert!(
                floor - STOREY - 2 * SWAY <= low && high < floor + HALL[1][1],
                "{piece:?}"
            );
            // One in five of the many kinds, block by block.
            if kind != 3 && i % 5 != 0 {
                continue;
            }
            seen[kind] += 1;
            let nodes = nodes.map(|at| net.cell_of(at));
            for z in reach.min[2]..=reach.max[2] {
                for x in reach.min[0]..=reach.max[0] {
                    if piece.rows(x, z, WHOLE).is_empty() {
                        continue;
                    }
                    let cell = net.cell_of(middle(x, z));
                    let stays = (0..2).all(|a| {
                        let first = nodes[0][a].min(nodes[1][a]) - round;
                        let last = nodes[0][a].max(nodes[1][a]) + round;
                        (first..=last).contains(&cell[a])
                    });
                    assert!(stays, "{piece:?} at {x} {z}, cell {cell:?} from {nodes:?}");
                }
            }
        }
    }
    assert!(seen.iter().all(|&n| n > 100), "pieces seen: {seen:?}");
}

/// **A piece keeps to its box**, which is all that a job looks at first; and what
/// rock with a low number leaves of it lies in what a higher number leaves.
#[test]
fn a_piece_keeps_to_its_box_and_shrinks_with_the_number() {
    let all = Network::new(11).over(&plain, [-600, -100, -600], [600, 120, 600]);
    let mut filled = 0;
    for (reach, piece) in all.pieces().step_by(5) {
        for z in reach.min[2] - 2..=reach.max[2] + 2 {
            for x in reach.min[0] - 2..=reach.max[0] + 2 {
                let mut inner = 0..0;
                for number in 0..=WHOLE {
                    let rows = piece.rows(x, z, number);
                    if !rows.is_empty() {
                        assert!(reach.holds([x, rows.start, z]), "{piece:?}: {x} {z}");
                        assert!(reach.holds([x, rows.end - 1, z]), "{piece:?}: {x} {z}");
                    }
                    let holds =
                        inner.is_empty() || rows.start <= inner.start && inner.end <= rows.end;
                    assert!(holds, "{piece:?}: {x} {z}, {inner:?} in {rows:?}");
                    inner = rows;
                }
                filled += inner.len();
            }
        }
    }
    assert!(filled > 100_000, "{filled} blocks");
}

/// **A box asked at once is its blocks asked one by one**, with everything that can
/// stand in one and with rock of every number: a chunk, and one with the blocks
/// round it.
#[test]
fn a_box_is_what_its_blocks_are() {
    let net = Network::new(14);
    let whole = blocks([-480, -32, -480], [960, 160, 960]);
    let all = net.over(&plain, whole.min, whole.max);
    let number = |[x, y, z]: [i32; 3]| (hash3(14, x.into(), y.into(), z.into()) % 5) as u8;
    let (mut hollow, mut boxes) = (0, 0);
    for i in 0..600 {
        // A chunk that a piece reaches, so none of them is all rock for nothing.
        let h = hash(14, i, 9);
        let (reach, _) = &all.0[one_of(h, 3, all.0.len() as i64) as usize];
        let chunk = within(reach, h).map(|v| v & !15);
        let area = match i % 2 {
            0 => blocks(chunk, [16; 3]),
            _ => blocks(chunk.map(|v| v - 1), [34, 34, 19]),
        };
        let found = net.over(&plain, area.min, area.max);
        let at_once = found.carve(area, &number);
        let mut here = 0;
        for z in area.min[2]..=area.max[2] {
            for y in area.min[1]..=area.max[1] {
                for x in area.min[0]..=area.max[0] {
                    let alone = found.shape(x, y, z, &|| number([x, y, z]));
                    assert_eq!(at_once.holds([x, y, z]), Some(alone), "{x} {y} {z}");
                    here += u32::from(alone);
                }
            }
        }
        let outside = [area.max[0] + 1, area.min[1], area.min[2]];
        assert_eq!(at_once.holds(outside), None);
        hollow += here;
        boxes += u32::from(here > 0);
    }
    assert!(
        hollow > 40_000 && boxes > 300,
        "{hollow} blocks in {boxes} boxes"
    );
}

/// **Two cracks meet only at a node.** A crack keeps to the cells of its two nodes,
/// so only cracks of one node can come near each other; and those part at the node
/// and stay apart.
#[test]
fn two_cracks_meet_only_at_a_node() {
    // Which side of the line through two places a third lies on.
    let side = |a: Place, b: Place, c: Place| {
        let [bx, bz] = [b[0] - a[0], b[1] - a[1]];
        (bx * (c[1] - a[1]) - bz * (c[0] - a[0])).signum()
    };
    let touch = |[a, b]: [Place; 2], [c, d]: [Place; 2]| {
        side(a, b, c) * side(a, b, d) <= 0 && side(c, d, a) * side(c, d, b) <= 0
    };
    for seed in 0..4 {
        let net = Network::new(seed);
        for node in (0..10_000).map(|i| [i % 100 - 50, i / 100]) {
            let lines = Crack::of(node).map(|(crack, end)| {
                let mut points = line_of(&net, crack).points;
                if end == 1 {
                    points.reverse();
                }
                points
            });
            for (i, a) in lines.iter().enumerate() {
                assert_eq!(a[0], net.node(node));
                for b in &lines[..i] {
                    // The two first stretches have the node in common, and nothing
                    // else if they leave it in two directions.
                    let ahead = |p: Place| [p[0] - a[0][0], p[1] - a[0][1]];
                    let ([ax, az], [bx, bz]) = (ahead(a[1]), ahead(b[1]));
                    let parts = side(a[0], a[1], b[1]) != 0 || ax * bx + az * bz < 0;
                    assert!(parts, "seed {seed}, node {node:?}: one direction");
                    for (k, m) in (0..9).map(|n| (n / 3, n % 3)).skip(1) {
                        let (a, b) = ([a[k], a[k + 1]], [b[m], b[m + 1]]);
                        assert!(!touch(a, b), "seed {seed}, node {node:?}: {a:?} {b:?}");
                    }
                }
            }
        }
    }
}

/// How often something happened, and that it is as often as it was to be: within
/// four times the spread that chance gives.
#[derive(Default)]
struct Share {
    hit: u32,
    of: u32,
}

impl Share {
    fn add(&mut self, hit: bool) {
        self.hit += u32::from(hit);
        self.of += 1;
    }

    fn is(&self, what: &str, want: f64) {
        let (of, got) = (f64::from(self.of), f64::from(self.hit) / f64::from(self.of));
        let spread = (want * (1.0 - want) / of).sqrt();
        assert!(self.of > 500, "{what}: only {of} to count");
        let off = (got - want).abs() / spread;
        assert!(
            off < 4.0,
            "{what}: {got:.4} of {of}, not {want:.4} ({off:.1})"
        );
    }
}

/// **Every draw keeps its share, and no two go together**, over 100,000 cracks: what
/// a crack is, how large, and what stands where they meet. Two draws from one
/// stream would open two cracks together.
#[test]
fn the_draws_keep_their_shares() {
    let net = Network::new(12);
    let job = Job::new(&net, &plain, [0, 0], [249, 199]);
    let open = f64::from(GALLERY_CHANCE) / 256.0;
    let ramp = f64::from(GALLERY_CHANCE / RAMP_SHARE) / 256.0;
    let is_open = |axis, near, storey| job.drawn(Crack { axis, near }, storey) == Way::Gallery;
    let [mut galleries, mut large, mut both_axes, mut both_storeys, mut in_line] =
        [(); 5].map(|()| Share::default());
    let [mut east, mut west] = [(); 2].map(|()| Share::default());
    let [mut narrow, mut low, mut narrow_and_low] = [(); 3].map(|()| Share::default());
    let [mut halls, mut rooms, mut small, mut chambers, mut shafts] =
        [(); 5].map(|()| Share::default());
    let [mut north, mut north_west] = [(); 2].map(|()| Share::default());
    let [mut highest, mut lowest, mut alike] = [(); 3].map(|()| Share::default());
    for near in (0..50_000).map(|i| [i % 250, i / 250]) {
        for axis in [0, 1] {
            let crack = Crack { axis, near };
            let drawn = job.drawn(crack, 1);
            galleries.add(drawn == Way::Gallery);
            east.add(drawn == Way::Ramp(1));
            west.add(drawn == Way::Ramp(0));
            if drawn != Way::Gallery {
                continue;
            }
            both_storeys.add(is_open(axis, near, 2));
            in_line.add(is_open(axis, crack.far(), 1));
            if axis == 0 {
                both_axes.add(is_open(1, near, 1));
            }
            let Some(Piece::Passage { wide, high, .. }) =
                job.passage(crack, line_of(&net, crack), 1)
            else {
                panic!("an open crack is a gallery")
            };
            let is_large = wide >= LARGE_GALLERY[0][0];
            assert_eq!(is_large, high >= LARGE_GALLERY[1][0], "{wide} by {high}");
            large.add(is_large);
            if !is_large {
                narrow.add(wide == GALLERY[0][0]);
                low.add(high == GALLERY[1][0]);
                if wide == GALLERY[0][0] {
                    narrow_and_low.add(high == GALLERY[1][0]);
                }
            }
        }
        // A node lies as often on the one side of its cell's middle as on the other.
        let [i, j] = near.map(|v| i64::from(v) * PARTS + PARTS / 2);
        let ([x, z], [mx, mz]) = (net.node(near), net.place([i, j]));
        let is_before = |axis: [i64; 2]| {
            let [a, b] = net.place(axis);
            (x - mx) * a + (z - mz) * b < 0
        };
        north.add(is_before([0, PARTS]));
        if is_before([0, PARTS]) {
            north_west.add(is_before([PARTS, 0]));
        }
        let [here, over] = [1, 2].map(|storey| net.floor(near, storey) - floor_of(storey));
        highest.add(here == SWAY);
        lowest.add(here == -SWAY);
        alike.add(here == over);
        let [room, shaft] = job.meeting(near, 1);
        let ends = job.ends(near, 1);
        let radius = room.map(|room| match room {
            Piece::Room { radii, .. } => radii[0],
            other => panic!("{other:?} for a room"),
        });
        let is_hall = radius.is_some_and(|r| r >= HALL[0][0]);
        match ends {
            0 => assert_eq!([room, shaft], [None; 2]),
            1 => chambers.add(radius.is_some()),
            _ => halls.add(is_hall),
        }
        if !is_hall && ends == 2 {
            small.add(radius.is_some());
        }
        if ends > 2 {
            rooms.add(is_hall || radius.is_some_and(|r| r >= ROOM[0][0]));
        }
        if ends > 0 && job.ends(near, 0) > 0 {
            shafts.add(shaft.is_some());
        }
    }
    galleries.is("a gallery", open);
    both_axes.is("a gallery south of a node with one east", open);
    both_storeys.is("a gallery over a gallery", open);
    in_line.is("a gallery on from a gallery", open);
    east.is("a ramp down to the far node", ramp);
    west.is("a ramp down to the near node", ramp);
    large.is("a large gallery", 1.0 / f64::from(LARGE));
    narrow.is("a gallery 3 wide", 0.25);
    low.is("a gallery 3 high", 1.0 / 3.0);
    narrow_and_low.is("a gallery 3 wide that is 3 high", 1.0 / 3.0);
    north.is("a node before the middle of its cell", 0.5);
    north_west.is("a node before the middle along both axes", 0.5);
    let seventh = 1.0 / f64::from(2 * SWAY + 1);
    highest.is("a floor as high as it can lie", seventh);
    lowest.is("a floor as low as it can lie", seventh);
    alike.is("a floor as high on its storey as the one over it", seventh);
    halls.is("a great hall", 1.0 / f64::from(HALLS));
    small.is("a small room", 1.0 / f64::from(SMALL_ROOMS));
    chambers.is("a chamber", 1.0 / f64::from(CHAMBERS));
    shafts.is("a shaft", 1.0 / f64::from(SHAFTS));
    assert_eq!(rooms.hit, rooms.of, "a room where three ways meet");
}

/// **No cave lies over the main levels or under the deep**, the main levels are
/// alike, and each storey under them has fewer. Far down, at 700 blocks as at
/// 20,000, and high up a chunk finds that out from the levels of the valleys round it
/// and no draw at all.
#[test]
fn nothing_under_the_deep_and_nothing_over_the_main_levels() {
    for valley in [20, 50, 131, 400] {
        let net = Network::new(valley as u64);
        let all = net.over(&|_| valley, [0, -20_000, 0], [6_399, 4_000, 6_399]);
        let mut galleries = [0i32; 14];
        let highest = (valley + MAIN_ABOVE - STOREY_BASE).div_euclid(STOREY);
        for (_, piece) in all.pieces() {
            let floors = match *piece {
                Piece::Passage { floors, .. } | Piece::Shaft { floors, .. } => floors,
                Piece::Room { floor, .. } => [floor; 2],
            };
            let storeys = floors.map(storey_of);
            if matches!(piece, Piece::Passage { .. }) && !piece.is_ramp() {
                assert_eq!(storeys[0], storeys[1], "{piece:?}");
                galleries[(highest - storeys[0]) as usize] += 1;
            }
            for over in storeys.map(|storey| floor_of(storey) - valley) {
                assert!(-DEEP_END < over && over <= MAIN_ABOVE, "{piece:?}: {over}");
            }
        }
        // Four main levels, five where the lowest is right at their edge.
        let lowest = (valley - MAIN_BELOW - STOREY_BASE + STOREY - 1).div_euclid(STOREY);
        let main = (highest - lowest + 1) as usize;
        assert!((4..=5).contains(&main), "{main} main levels");
        let [a, b] = CELL.map(|v| (v / BLOCK) as f64);
        let cracks = 2.0 * 6_400.0 * 6_400.0 / (a * a + b * b);
        let open = f64::from(GALLERY_CHANCE) / 256.0;
        for (k, &n) in galleries.iter().enumerate() {
            let over = floor_of(highest - k as i32) - valley;
            let want = if k < main {
                cracks * open
            } else {
                cracks * open * f64::from((DEEP_END + over).max(0)) / 288.0
            };
            // (One in 256 is the finest a chance can be.)
            let off = (f64::from(n) - want).abs();
            assert!(
                off < 80.0 + 4.0 * want.sqrt(),
                "{over} over the valley: {n}, not {want}"
            );
        }
    }
    let net = Network::new(6);
    let reads = Cell::new(0);
    let counted = |square| {
        reads.set(reads.get() + 1);
        valleys(square)
    };
    for y in [-20_000, -720, 720, 20_000] {
        reads.set(0);
        let asked = ASKED.get();
        let found = net.over(&counted, [248, y, 248], [263, y + 15, 263]);
        assert!(found.is_empty());
        assert!(reads.get() <= 9, "{} reads at {y}", reads.get());
        // The level of a valley is a draw itself on this land.
        assert_eq!(ASKED.get() - asked, reads.get(), "draws at {y}");
    }
}

/// **A person walks every passage from end to end**, a gallery that rises and falls as
/// much as a ramp to the next storey: by itself, and with everything round it in
/// place, the passages beside it at its ends and the rooms and the halls it goes
/// through, those of a node beside it too. In rock that leaves it whole and in rock
/// that leaves a slit.
#[test]
fn a_passage_can_be_walked_from_end_to_end() {
    let net = Network::new(7);
    let all = net.over(&plain, [-3_600, -30, -3_600], [3_600, 130, 3_600]);
    let halls = all.pieces().filter_map(|(reach, piece)| match *piece {
        Piece::Room { at, radii, .. } if radii[0] >= HALL[0][0] => Some((reach, at)),
        _ => None,
    });
    let halls: Vec<_> = halls.collect();
    let (mut walked, mut by_a_hall) = ([0; 2], [0; 2]);
    let mut climbs = 0;
    for (reach, piece) in all.pieces() {
        let Piece::Passage { line, floors, .. } = *piece else {
            continue;
        };
        // One that a hall can reach, of a node where it does not end.
        let ends = [line.points[0], line.points[3]];
        let is_by_a_hall = halls
            .iter()
            .any(|(hall, at)| hall.meets(reach) && !ends.contains(at));
        let kind = usize::from(piece.is_ramp());
        if walked[kind] >= 200 && !is_by_a_hall {
            continue;
        }
        let near = net.over(&plain, reach.min, reach.max);
        // A shaft can take the landing at its node: who comes from the passage has
        // passed its last step there.
        let length = line.length() / BLOCK;
        let ends = |out: i64| {
            [out, length - out].map(|at| {
                let [x, z] = column(line.at(at * BLOCK));
                [x, piece.rows(x, z, WHOLE).start, z]
            })
        };
        for number in [0, 2, WHOLE] {
            let alone = |[x, y, z]: [i32; 3]| piece.rows(x, z, number).contains(&y);
            let in_place = |[x, y, z]: [i32; 3]| near.shape(x, y, z, &|| number);
            let ways: [(Hollow, i64); 2] = [(&alone, 0), (&in_place, 5)];
            for (hollow, out) in ways {
                let [from, to] = ends(out);
                let way = on_foot(hollow, from, reach);
                assert!(way.contains(&to), "number {number}, {out}: {piece:?}");
            }
        }
        walked[kind] += 1;
        by_a_hall[kind] += usize::from(is_by_a_hall);
        climbs += usize::from(kind == 0 && (floors[0] - floors[1]).abs() > 2);
    }
    println!("walked: {walked:?}, by a hall: {by_a_hall:?}, {climbs} that climb");
    assert!(
        walked.iter().all(|&n| n >= 200) && climbs > 50,
        "{walked:?}"
    );
    assert!(by_a_hall[0] > 15 && by_a_hall[1] > 5, "{by_a_hall:?}");
}

/// **A passage narrows to a slit where nothing goes on, and nowhere else**: at every
/// other end it is as high as along its line.
#[test]
fn a_passage_narrows_only_to_a_dead_end() {
    let all = Network::new(15).over(&plain, [-1_600, 0, -1_600], [1_600, 45, 1_600]);
    // The ends of a passage: a place and the floor there.
    let ends_of =
        |line: &Line, floors: [i32; 2]| [(line.points[0], floors[0]), (line.points[3], floors[1])];
    let mut ends = [0; 2];
    for (_, piece) in all.pieces() {
        let Piece::Passage {
            line, floors, high, ..
        } = *piece
        else {
            continue;
        };
        for end in ends_of(&line, floors) {
            let [x, z] = column(end.0);
            // Everything at a node nearer to the edge need not be in the list.
            if x.abs() > 1_450 || z.abs() > 1_450 {
                continue;
            }
            let goes_on = piece.is_ramp()
                || all.pieces().any(|(_, other)| match *other {
                    Piece::Passage {
                        line: l, floors: f, ..
                    } => l != line && ends_of(&l, f).contains(&end),
                    Piece::Room { at, floor, .. } => (at, floor) == end,
                    Piece::Shaft { at, floors, .. } => (at, floors[0]) == end,
                });
            let rows = piece.rows(x, z, WHOLE).len() as i32;
            assert_eq!(rows, if goes_on { high } else { 3 }, "{piece:?} at {x} {z}");
            // (One that is three rows high is so to its end.)
            ends[usize::from(goes_on)] += usize::from(high > 3);
        }
    }
    assert!(ends.iter().all(|&n| n > 100), "{ends:?}");
}

/// **Where passages meet, one can walk from each to every other**: past a shaft,
/// over the first steps of a ramp, through a room or a hall. And who comes down a
/// shaft can walk away from its foot.
#[test]
fn every_way_out_of_a_node_can_be_reached_on_foot() {
    let net = Network::new(9);
    let job = Job::new(&net, &plain, [0, 0], [31, 31]);
    // Rock of every kind, changing every few blocks.
    let mixed = |[x, y, z]: [i32; 3]| {
        let of = |v: i32| i64::from(v.div_euclid(3));
        (hash3(9, of(x), of(y), of(z)) % 5) as u8
    };
    let [mut joined, mut past_a_shaft, mut under_a_shaft, mut at_a_ramp] = [0; 4];
    for (node, storey) in (0..3_072).map(|i| ([i % 32, i / 32 % 32], i / 1_024)) {
        let floor = net.floor(node, storey);
        let [x, z] = column(net.node(node));
        let foot = [x, floor, z];
        let area = blocks([x - 16, floor - 14, z - 16], [33, 30, 33]);
        // Twelve blocks along each passage that ends here.
        let mut ways = Vec::new();
        for (crack, end) in Crack::of(node) {
            let line = line_of(&net, crack);
            let out = [12, line.length() / BLOCK - 12][end];
            let [x, z] = column(line.at(out * BLOCK));
            for storey in [storey, storey + 1] {
                let Some(piece) = job.passage(crack, line, storey) else {
                    continue;
                };
                let at = piece.rows(x, z, WHOLE).start;
                if (at - floor).abs() < STOREY / 2 {
                    ways.push([x, at, z]);
                    at_a_ramp += usize::from(piece.is_ramp());
                }
            }
        }
        assert_eq!(ways.len(), job.ends(node, storey), "node {node:?}");
        let [_, shaft] = job.meeting(node, storey);
        let [_, from_above] = job.meeting(node, storey + 1);
        if shaft.is_some() {
            past_a_shaft += 1;
        } else if !ways.is_empty() {
            ways.push(foot);
            under_a_shaft += usize::from(from_above.is_some());
        }
        let Some((&from, others)) = ways.split_first() else {
            continue;
        };
        let all = net.over(&plain, area.min, area.max);
        type Number<'a> = &'a dyn Fn([i32; 3]) -> u8;
        let numbers: [Number; 3] = [&|_| WHOLE, &|_| 0, &mixed];
        for (k, number) in numbers.into_iter().enumerate() {
            let hollow = |b: [i32; 3]| all.shape(b[0], b[1], b[2], &|| number(b));
            let way = on_foot(&hollow, from, &area);
            for to in others {
                let to_there = way.contains(to);
                assert!(
                    to_there,
                    "node {node:?}, storey {storey}, rock {k}: {from:?} {to:?}"
                );
                joined += 1;
            }
        }
    }
    let counts = [joined, past_a_shaft, under_a_shaft, at_a_ramp];
    assert!(counts.iter().all(|&n| n > 200), "{counts:?}");
}

/// **A shaft goes down into a cave**: a straight fall from its mouth to the floor of
/// the storey below, whatever stands round it.
#[test]
fn a_shaft_ends_in_open_cave() {
    let all = Network::new(10).over(&plain, [-1_200, -30, -1_200], [1_200, 110, 1_200]);
    let mut seen = 0;
    for (reach, piece) in all.pieces() {
        let Piece::Shaft {
            at,
            floors: [top, foot],
            ..
        } = *piece
        else {
            continue;
        };
        let near = Cracks(all.pieces().filter(|p| p.0.meets(reach)).copied().collect());
        let [x, z] = column(at);
        // It goes on down where the storey below has one at the same node.
        let goes_on = near.pieces().any(|(_, other)| {
            matches!(*other, Piece::Shaft { at: a, floors, .. } if a == at && floors[0] == foot)
        });
        for number in [0, WHOLE] {
            let hollow = |y| near.shape(x, y, z, &|| number);
            assert!((foot..top + 2).all(hollow), "{piece:?}");
            assert_eq!(hollow(foot - 1), goes_on, "{piece:?}");
        }
        seen += 1;
    }
    assert!(seen > 100, "{seen} shafts");
}

/// **No area asks far away**: the valleys it reads lie in the squares of the land that
/// come within [`READS`] blocks of it, and one of them does lie that far out.
#[test]
fn no_valley_far_away_is_read() {
    let net = Network::new(16);
    let mut farthest = 0;
    for i in 0..4_000 {
        let h = hash(16, i, 1);
        let place = blocks([-4_000, -300, -4_000], [8_000, 500, 8_000]);
        let size = [1, 16, 34][i as usize % 3];
        let area = blocks(within(&place, h), [size; 3]);
        let far = Cell::new(0);
        let valley = |square: [i32; 2]| {
            // How far the square's nearest block lies from the area.
            for (a, b) in [(0, 0), (1, 2)] {
                let first = square[a] * VALLEY_SQUARE;
                let last = first + VALLEY_SQUARE - 1;
                let off = (first - area.max[b]).max(area.min[b] - last);
                far.set(far.get().max(off));
            }
            50
        };
        net.over(&valley, area.min, area.max);
        assert!(far.get() <= READS, "{area:?}: {} blocks", far.get());
        farthest = farthest.max(far.get());
    }
    assert!(farthest > READS / 2, "{farthest} blocks at the farthest");
}

/// **A chunk asks some dozens of draws** on the main levels, where every storey has
/// caves, and none at all far under them or over them.
#[test]
fn a_chunk_asks_some_dozens_of_draws() {
    let net = Network::new(13);
    let mut draws: Vec<u64> = (0..1_000)
        .map(|i| {
            let h = hash(13, i, 0);
            let at = [one_of(h, 0, 200), one_of(h, 1, 7), one_of(h, 2, 200)];
            let [x, y, z] = at.map(|v| v as i32 * 16);
            let before = ASKED.get();
            net.over(&plain, [x, y, z], [x + 15, y + 15, z + 15]);
            ASKED.get() - before
        })
        .collect();
    draws.sort_unstable();
    let [middle, most] = [draws[500], draws[999]];
    println!("draws for a chunk: {middle} in the middle, {most} at the most");
    assert!(middle < 60 && most < 250, "{middle} and {most} draws");
    for y in [-20_000, -400, 200, 2_000] {
        let before = ASKED.get();
        assert!(net.over(&plain, [0, y, 0], [15, y + 15, 15]).is_empty());
        assert_eq!(ASKED.get(), before, "draws at {y}");
    }
}

/// The network itself, pinned: every machine finds these pieces and these blocks,
/// and a changed draw moves every cave of every world.
#[test]
fn the_network_is_the_same_on_every_system() {
    let numbers = |piece: &Piece| -> Vec<i64> {
        let line = |line: &Line| line.points.iter().flatten().copied().collect::<Vec<_>>();
        let (places, sizes) = match piece {
            Piece::Passage {
                line: l,
                floors: [a, b],
                wide,
                high,
                shut,
            } => {
                let shut = shut.map(i32::from);
                (line(l), vec![0, *a, *b, *wide, *high, shut[0], shut[1]])
            }
            Piece::Room {
                at,
                floor,
                radii: [a, b],
                high,
            } => (at.to_vec(), vec![1, *floor, *a, *b, *high]),
            Piece::Shaft {
                at,
                floors: [a, b],
                radius,
            } => (at.to_vec(), vec![2, *a, *b, *radius]),
        };
        places
            .into_iter()
            .chain(sizes.into_iter().map(i64::from))
            .collect()
    };
    let digest = |seed, min: [i32; 3]| {
        let area = blocks(min, [768, 256, 768]);
        let all = Network::new(seed).over(&valleys, area.min, area.max);
        let pieces = all.pieces().flat_map(|(_, piece)| numbers(piece));
        let pieces = pieces.fold(0, |sum, n| hash(sum, n, 0));
        let mut hollow = 0;
        for i in 0..200_000 {
            let [x, y, z] = within(&area, hash(seed, i, 3));
            hollow += u32::from(all.shape(x, y, z, &|| (i % 5) as u8));
        }
        (all.0.len(), pieces, hollow)
    };
    let pinned = [
        (605, 0x3afa_3744_185c_0561, 456),
        (240, 0x643f_d9dc_f45a_bf29, 148),
        (632, 0xb816_6711_5438_1c67, 469),
    ];
    let found = [
        digest(1_000, [0, -40, 0]),
        digest(2_000, [-12_345, -300, 6_789]),
        digest(3_000, [30_000_000, 0, -30_000_000]),
    ];
    assert_eq!(found, pinned, "{found:#x?}");
}
