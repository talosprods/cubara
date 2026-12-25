//! The rule held to what `docs/WATER_FLOW.md` §9 asks of it (T2 to T17, T40 and
//! T42), in boxes of cells small enough to look at.
//!
//! In a drawing `.` is open, `#` rock, `S` a source, `~` still water, `a` to `g`
//! a river's cell of reach 0 to 6, `1` to `7` flowing and `v` falling water. A
//! plan is one layer seen from above, x to the right and z down; a section is
//! seen from the side, x to the right and up is up.

use std::cell::RefCell;

use super::*;

mod land;

type Cell = [i32; 3];
/// Blocks placed or taken on one tick.
type Edits = Vec<(Cell, u8)>;

/// A seeded stream of numbers (splitmix64), the same on every machine.
struct Rng(u64);

impl Rng {
    fn draw(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut v = self.0;
        v = (v ^ (v >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        v = (v ^ (v >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        v ^ (v >> 31)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.draw() % n as u64) as usize
    }

    fn percent(&mut self, share: usize) -> bool {
        self.below(100) < share
    }

    fn shuffle<T>(&mut self, all: &mut [T]) {
        for i in (1..all.len()).rev() {
            all.swap(i, self.below(i + 1));
        }
    }
}

/// A box of cells for a world: rock beside it and under it, air above it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Tank {
    low: Cell,
    size: [i32; 3],
    cell: Vec<u8>,
    /// What the generator made there.
    gen: Vec<u8>,
    rules: Rules,
}

impl Tank {
    /// Open air over `thick` layers of rock.
    fn ground(size: [i32; 3], thick: i32) -> Self {
        let cells = size.iter().product::<i32>() as usize;
        let mut tank = Tank {
            low: [0; 3],
            size,
            cell: vec![OPEN; cells],
            gen: vec![OPEN; cells],
            rules: Rules::GAME,
        };
        tank.make_all(|[_, y, _]| if y < thick { SOLID } else { OPEN });
        tank
    }

    fn index(&self, p: Cell) -> Option<usize> {
        let [x, y, z] = [0, 1, 2].map(|i| p[i] - self.low[i]);
        let [wide, high, deep] = self.size;
        let inside = (0..wide).contains(&x) && (0..high).contains(&y) && (0..deep).contains(&z);
        inside.then(|| ((y * deep + z) * wide + x) as usize)
    }

    fn read(&self, from: &[u8], p: Cell) -> u8 {
        match self.index(p) {
            Some(i) => from[i],
            None if p[1] >= self.low[1] + self.size[1] => OPEN,
            None => SOLID,
        }
    }

    fn cells(&self) -> impl Iterator<Item = Cell> {
        let ([a, b, c], [wide, high, deep]) = (self.low, self.size);
        (b..b + high).flat_map(move |y| {
            (c..c + deep).flat_map(move |z| (a..a + wide).map(move |x| [x, y, z]))
        })
    }

    /// The generator's work: `code` in the cell at `p`.
    fn make(&mut self, p: Cell, code: u8) {
        let i = self.index(p).expect("a cell of the tank");
        (self.cell[i], self.gen[i]) = (code, code);
    }

    fn make_all(&mut self, code: impl Fn(Cell) -> u8) {
        for p in self.cells() {
            self.make(p, code(p));
        }
    }

    /// An edit from outside. Water put where the generator has water of its own
    /// is the generator's again.
    fn put(&mut self, p: Cell, code: u8) {
        let made = self.gen(p);
        let code = if code == SOURCE && pinned(made) {
            made
        } else {
            code
        };
        self.set(p, code);
    }

    fn count(&self, counts: impl Fn(u8) -> bool) -> usize {
        self.cell.iter().filter(|&&code| counts(code)).count()
    }

    /// How many cells are not what the generator made.
    fn differ(&self) -> usize {
        self.cell
            .iter()
            .zip(&self.gen)
            .filter(|(a, b)| a != b)
            .count()
    }

    /// The same tank standing somewhere else, so that chunk borders cross it
    /// elsewhere.
    fn moved(&self, by: Cell) -> Self {
        Tank {
            low: add(self.low, by),
            ..self.clone()
        }
    }

    /// The cells that the rule would change.
    fn unrest(&self) -> Vec<Cell> {
        self.cells()
            .filter(|&p| next(self, p) != self.cell(p))
            .collect()
    }

    fn plan(&self, y: i32) -> String {
        let [wide, _, deep] = self.size;
        let row = |z: i32| (0..wide).map(|x| drawn(self.cell([x, y, z]))).collect();
        (0..deep).map(row).collect::<Vec<String>>().join("\n")
    }

    fn section(&self, z: i32) -> String {
        let [wide, high, _] = self.size;
        let row = |y: i32| (0..wide).map(|x| drawn(self.cell([x, y, z]))).collect();
        (0..high).rev().map(row).collect::<Vec<String>>().join("\n")
    }
}

impl FluidView for Tank {
    fn cell(&self, p: Cell) -> u8 {
        self.read(&self.cell, p)
    }

    fn gen(&self, p: Cell) -> u8 {
        self.read(&self.gen, p)
    }

    fn rules(&self) -> Rules {
        self.rules
    }
}

impl FluidWorld for Tank {
    fn work_out(&mut self, stratum: Stratum, cells: &[(ChunkCoord, Cell)]) -> Vec<Change> {
        cells
            .iter()
            .filter_map(|&(_, p)| stratum.ask(self, p))
            .collect()
    }

    fn set(&mut self, p: Cell, code: u8) {
        let i = self.index(p).expect("water stays in the tank");
        self.cell[i] = code;
    }
}

fn add(a: Cell, b: Cell) -> Cell {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn chunk_of(p: Cell) -> ChunkCoord {
    ChunkCoord::from_block(p[0], p[1], p[2])
}

/// Moving water, of any level.
fn moves(code: u8) -> bool {
    water(code) && !standing(code)
}

fn drawn(code: u8) -> char {
    match code {
        OPEN => '.',
        SOLID => '#',
        SOURCE => 'S',
        STILL => '~',
        POOL => '=',
        FALLING => 'v',
        _ if is_river(code) => (b'a' + feed(code)) as char,
        _ => (b'0' + feed(code)) as char,
    }
}

#[track_caller]
fn looks_like(drawing: String, wanted: &[&str]) {
    let wanted = wanted.join("\n");
    assert!(drawing == wanted, "\n{drawing}\n\nwanted:\n{wanted}\n");
}

/// A tank with its queue and its clock.
#[derive(Clone)]
struct Run {
    tank: Tank,
    queue: FluidQueue,
    now: u64,
    budget: usize,
    /// The lowest and the highest layer that changed since the water last rested.
    layers: Option<(i32, i32)>,
}

/// What a disturbance came to.
#[derive(Clone, Copy, Debug, Default)]
struct Settled {
    ticks: u64,
    /// Cells asked of what moves: what the budget is spent on.
    asked: usize,
    /// Cells that changed, each time they did.
    changed: usize,
    /// Standing cells the rule made.
    made: usize,
    layers: usize,
}

impl Run {
    fn new(tank: &Tank) -> Self {
        Run {
            tank: tank.clone(),
            queue: FluidQueue::default(),
            now: 0,
            budget: usize::MAX,
            layers: None,
        }
    }

    fn with_budget(tank: &Tank, budget: usize) -> Self {
        Run {
            budget,
            ..Run::new(tank)
        }
    }

    fn edit(&mut self, edits: &[(Cell, u8)]) -> &mut Self {
        for &(p, code) in edits {
            self.tank.put(p, code);
            self.queue.changed(p, true, self.now);
            self.reaches(p[1]);
        }
        self
    }

    fn reaches(&mut self, y: i32) {
        let (low, high) = self.layers.unwrap_or((y, y));
        self.layers = Some((low.min(y), high.max(y)));
    }

    /// The next tick on which something is due.
    fn tick(&mut self) -> Stepped {
        let due = self.queue.next_due().expect("something waits");
        self.now = due.max(self.now + 1);
        let stepped = step(
            &mut self.tank,
            &mut self.queue,
            self.now,
            self.budget,
            |_| true,
        );
        for change in &stepped.changes {
            self.reaches(change.at[1]);
        }
        stepped
    }

    fn settle(&mut self) -> Settled {
        let from = self.now;
        let mut all = Settled::default();
        while !self.queue.is_empty() {
            let stepped = self.tick();
            all.ticks = self.now - from;
            all.asked += stepped.asked_moving;
            all.changed += stepped.changes.len();
            all.made += stepped.changes.iter().filter(|c| standing(c.to)).count();
            // The slowest of all takes 600. A rule that never rests, under a budget,
            // asks for more cells than it works off: that is to be told before
            // they fill the memory.
            assert!(all.ticks < 20_000, "it does not settle: {all:?}");
        }
        let (low, high) = self.layers.take().unwrap_or((0, 0));
        all.layers = (high - low + 1) as usize;
        all
    }

    /// Asks every cell of the tank, so that it settles from whatever it is.
    fn ask_everything(&mut self) -> &mut Self {
        for p in self.tank.cells() {
            self.queue.ready.insert((self.now + FLUID_TICK, p));
            self.queue.standing.insert((self.now + FLUID_TICK, p));
        }
        self
    }
}

/// `tank` after `edits` were made in it on one tick and their water has settled.
fn settled(tank: &Tank, edits: &[(Cell, u8)]) -> Tank {
    let mut run = Run::new(tank);
    run.edit(edits).settle();
    run.tank
}

/// Everything a queue holds, whenever it is due.
fn waiting(queue: &FluidQueue) -> Vec<(Stratum, Cell)> {
    let standing = queue.standing.iter().map(|&(_, p)| (Stratum::Standing, p));
    let moving = queue.ready.iter().map(|&(_, p)| (Stratum::Moving, p));
    standing.chain(moving).collect()
}

/// The same edits worked off in place: one cell at a time in a random order,
/// each written at once. No tick, no snapshot, no budget.
fn settled_in_place(tank: &Tank, edits: &[(Cell, u8)], rng: &mut Rng) -> Tank {
    let mut run = Run::new(tank);
    run.edit(edits);
    let mut tank = run.tank;
    let mut wait = waiting(&run.queue);
    let mut known: BTreeSet<_> = wait.iter().copied().collect();
    for asked in 0.. {
        assert!(asked < 20_000_000, "it does not settle in place");
        if wait.is_empty() {
            break;
        }
        let (stratum, p) = wait.swap_remove(rng.below(wait.len()));
        known.remove(&(stratum, p));
        if let Some(change) = stratum.ask(&tank, p) {
            tank.set(p, change.to);
            let mut queue = FluidQueue::default();
            queue.changed(p, structural(change.from, change.to), 0);
            wait.extend(waiting(&queue).into_iter().filter(|&w| known.insert(w)));
        }
    }
    tank
}

/// A world at rest, and what is done to it: each when the water of the one before
/// has settled.
struct Shape {
    name: &'static str,
    tank: Tank,
    edits: Vec<Edits>,
}

/// Every disturbance of every shape: the shape's name and which of its edits,
/// the world at rest before it, and the edits.
fn disturbances() -> Vec<(String, Tank, Edits)> {
    let mut all = Vec::new();
    for Shape { name, tank, edits } in shapes() {
        let mut rest = tank;
        assert_eq!(rest.unrest(), [] as [Cell; 0], "{name} is not at rest");
        for (n, edits) in edits.into_iter().enumerate() {
            let after = settled(&rest, &edits);
            all.push((format!("{name}, edit {n}"), rest, edits));
            rest = after;
        }
    }
    all
}

fn shapes() -> Vec<Shape> {
    vec![
        flat_ground(),
        ring(),
        wall_with_a_gap(),
        tower(),
        river_shape(),
        brook_shape(),
        lake_on_stairs(),
        pools(),
        cave_under_the_sea(),
        shore(),
        sources_in_an_l(),
    ]
}

/// A source on a plain, with pits dug and filled round it.
fn flat_ground() -> Shape {
    let source = [12, 2, 12];
    Shape {
        name: "flat ground",
        tank: Tank::ground([25, 5, 25], 2),
        edits: vec![
            vec![(source, SOURCE)],
            vec![([17, 1, 12], OPEN)],
            vec![([12, 1, 7], OPEN)],
            vec![([17, 1, 12], SOLID)],
            vec![([12, 2, 11], SOLID), ([13, 2, 12], SOLID)],
            vec![(source, OPEN)],
            vec![([14, 2, 14], SOURCE), ([16, 2, 14], SOURCE)],
            vec![([14, 2, 14], OPEN), ([15, 1, 14], OPEN)],
        ],
    }
}

/// A corridor one wide that runs round into itself, 32 cells long.
fn ring() -> Shape {
    let mut tank = Tank::ground([11, 4, 11], 4);
    tank.make_all(|[x, y, z]| {
        let on = |v: i32| v == 1 || v == 9;
        let within = (1..=9).contains(&x) && (1..=9).contains(&z);
        if y > 0 && within && (on(x) || on(z)) {
            OPEN
        } else {
            SOLID
        }
    });
    let (here, across) = ([5, 1, 1], [5, 1, 9]);
    Shape {
        name: "a ring",
        tank,
        edits: vec![
            vec![(here, SOURCE)],
            vec![(across, SOURCE)],
            vec![(here, OPEN)],
            vec![(here, SOURCE)],
            vec![(across, OPEN)],
            vec![(here, OPEN)],
        ],
    }
}

/// Two rooms with a wall between them that has one opening, off the source's own
/// row.
fn wall_with_a_gap() -> Shape {
    let mut tank = Tank::ground([13, 3, 11], 1);
    tank.make_all(|[x, y, z]| {
        if y == 0 || x == 6 && z != 7 {
            SOLID
        } else {
            OPEN
        }
    });
    let (source, gap) = ([3, 1, 5], [6, 1, 7]);
    Shape {
        name: "a wall with a gap",
        tank,
        edits: vec![
            vec![(source, SOURCE)],
            vec![(gap, SOLID)],
            vec![(gap, OPEN)],
            vec![(source, OPEN)],
        ],
    }
}

/// Water poured from a height over ground with steps and holes in it.
fn tower() -> Shape {
    let mut tank = Tank::ground([23, 16, 23], 4);
    let hole = |x: i32, z: i32| (x * 7 + z * 5) % 23 == 0;
    tank.make_all(|[x, y, z]| {
        let top = if x < 8 { 5 } else { 3 };
        if y <= top && !(y > 0 && hole(x, z)) {
            SOLID
        } else {
            OPEN
        }
    });
    let source = [11, 14, 11];
    Shape {
        name: "a tower",
        tank,
        edits: vec![
            vec![(source, SOURCE)],
            vec![([11, 9, 11], SOLID)],
            vec![([11, 9, 11], OPEN), ([11, 3, 11], OPEN)],
            vec![(source, OPEN)],
        ],
    }
}

/// The water top of [`river_tank`]'s column `x`: level, then a step of one every
/// second column, then a fall of five, then level.
fn river_top(x: i32) -> i32 {
    match x {
        ..10 => 18,
        10..22 => 18 - (x - 8) / 2,
        _ => 7,
    }
}

/// A river as the generator makes one: three wide and two deep, every reach there
/// is, and at its fall the curtain of `docs/WATER_FLOW.md` D8, if `curtain`.
fn river_tank(curtain: bool) -> Tank {
    let mut tank = Tank::ground([36, 22, 11], 0);
    tank.make_all(|[x, y, z]| {
        let top = river_top(x);
        let reach = |x: i32| (x % 7) as u8;
        if !(4..=6).contains(&z) {
            return if y <= top + 1 { SOLID } else { OPEN };
        }
        match y - top {
            ..=-2 => SOLID,
            -1 => river(0),
            0 => river(reach(x)),
            _ if curtain && x == 22 && y < river_top(21) => FALLING,
            _ if curtain && x == 22 && y == river_top(21) => flowing(reach(21) + 1),
            _ => OPEN,
        }
    });
    tank
}

/// A bank dug, a dam built and taken out, and stones in the fall.
fn river_shape() -> Shape {
    let all = |cells: &[Cell], code: u8| cells.iter().map(|&p| (p, code)).collect::<Edits>();
    let trench = [[5, 18, 7], [5, 18, 8], [5, 18, 9], [6, 18, 9], [6, 17, 9]];
    let dam = [
        [4, 17, 4],
        [4, 17, 5],
        [4, 17, 6],
        [4, 18, 4],
        [4, 18, 5],
        [4, 18, 6],
    ];
    Shape {
        name: "a river",
        tank: river_tank(true),
        edits: vec![
            all(&trench[..1], OPEN),
            all(&trench[1..], OPEN),
            all(&dam, SOLID),
            all(&trench, SOLID),
            all(&dam, OPEN),
            all(&[[22, 10, 5], [22, 12, 4]], SOLID),
            all(&[[21, 13, 7], [22, 12, 7]], OPEN),
            all(&[[22, 10, 5], [22, 12, 4]], OPEN),
            all(&[[14, 15, 5], [15, 15, 5]], SOLID),
            all(&[[14, 15, 5], [15, 15, 5]], OPEN),
        ],
    }
}

/// A brook one block wide, column by column from its spring: how high its water stands.
/// It runs on over two corners and down two steps. It is one of the generator's, on a
/// mountain of seed 2 (its second corner is at 195, 416, 171).
const BROOK: [&str; 10] = [
    "3........",
    ".3.......",
    ".22......",
    "..22.....",
    "...22....",
    "....2....",
    ".....2...",
    ".....22..",
    "......21.",
    ".......11",
];

/// The cells of [`BROOK`]'s water, from its spring down.
fn brook() -> Vec<Cell> {
    let row = |(z, row): (usize, &&'static str)| {
        let cells = row.chars().enumerate();
        cells.filter_map(move |(x, high)| {
            let y = high.to_digit(10)? as i32;
            Some([x as i32 + 1, y, z as i32 + 1])
        })
    };
    BROOK.iter().enumerate().flat_map(row).collect()
}

fn brook_tank() -> Tank {
    let water = brook();
    let mut tank = Tank::ground([11, 6, 12], 4);
    for (k, &[x, y, z]) in water.iter().enumerate() {
        tank.make([x, y, z], river((k % 7) as u8));
        for over in y + 1..4 {
            tank.make([x, over, z], OPEN);
        }
    }
    tank
}

/// Dams over all of the brook between a corner and a step, over its spring and over its
/// end, built and taken out, and a hole beside it.
fn brook_shape() -> Shape {
    let water = brook();
    let some = |of: std::ops::Range<usize>, code: u8| {
        water[of].iter().map(|&p| (p, code)).collect::<Edits>()
    };
    let end = water.len();
    let [x, y, z] = water[8];
    let hole = [[x + 1, y, z], [x + 1, y - 1, z], [x + 2, y - 1, z]];
    let hole = |code: u8| hole.iter().map(|&p| (p, code)).collect::<Edits>();
    Shape {
        name: "a brook",
        tank: brook_tank(),
        edits: vec![
            some(9..13, SOLID),
            some(9..13, OPEN),
            hole(OPEN),
            some(0..4, SOLID),
            some(0..4, OPEN),
            some(end - 5..end, SOLID),
            some(end - 5..end - 2, OPEN),
            some(end - 2..end, OPEN),
            hole(SOLID),
        ],
    }
}

/// A lake three deep behind a rim, over a slope of six stairs.
fn lake_on_stairs_tank() -> Tank {
    let mut tank = Tank::ground([36, 13, 13], 0);
    tank.make_all(|[x, y, z]| {
        let lake = (1..=7).contains(&x) && (3..=9).contains(&z);
        let ground = match x {
            _ if lake => 7,
            ..=8 => 11,
            _ => 9 - (x - 9) / 4,
        };
        if y <= ground {
            SOLID
        } else if lake && y <= 10 {
            STILL
        } else {
            OPEN
        }
    });
    tank
}

fn lake_on_stairs() -> Shape {
    let (top, under) = ([8, 10, 6], [8, 9, 6]);
    Shape {
        name: "a lake on stairs",
        tank: lake_on_stairs_tank(),
        edits: vec![
            vec![(top, OPEN)],
            vec![(under, OPEN), ([9, 9, 6], OPEN)],
            vec![(top, SOLID)],
            vec![(under, SOLID)],
            vec![(top, OPEN), ([8, 10, 5], OPEN), ([8, 10, 7], OPEN)],
            vec![([4, 10, 6], OPEN), ([4, 9, 6], OPEN), ([5, 10, 6], OPEN)],
            vec![(top, SOLID), ([8, 10, 5], SOLID), ([8, 10, 7], SOLID)],
        ],
    }
}

/// How far the higher pool of [`pools_tank`] reaches in row `z`: its end turns corners.
fn end_of_a_pool(z: i32) -> i32 {
    [9, 12, 8, 14][(z / 3) as usize % 4]
}

/// A canyon's river that stands in pools: two of them, one a block lower than the other,
/// and both run on over the ford between them. A plain a block higher lies round them.
fn pools_tank() -> Tank {
    let mut tank = Tank::ground([26, 8, 18], 0);
    tank.make_all(|[x, y, z]| {
        let wet = (2..=21).contains(&x) && (2..=13).contains(&z);
        let bed = if (6..=16).contains(&x) { 2 } else { 1 };
        let top = if x < end_of_a_pool(z) { 4 } else { 3 };
        match y {
            _ if y <= if wet { bed } else { 5 } => SOLID,
            _ if wet && y <= top => POOL,
            _ => OPEN,
        }
    });
    tank
}

/// The ford dug open on both its sides and closed with rock, and a ditch out of the higher
/// pool.
fn pools() -> Shape {
    let all = |cells: &[Cell], code: u8| cells.iter().map(|&p| (p, code)).collect::<Edits>();
    let under: Vec<Cell> = (2..=13)
        .flat_map(|z| [-1, 0].map(|d| [end_of_a_pool(z) + d, 2, z]))
        .collect();
    let dam: Vec<Cell> = under.iter().map(|p| add(*p, [0, 1, 0])).collect();
    let ditch = [[7, 4, 14], [7, 4, 15], [7, 4, 16], [8, 4, 16], [8, 3, 16]];
    Shape {
        name: "a river in pools",
        tank: pools_tank(),
        edits: vec![
            all(&under[..1], OPEN),
            all(&under, OPEN),
            all(&ditch[..1], OPEN),
            all(&ditch, OPEN),
            all(&dam, SOLID),
            all(&dam, OPEN),
            all(&ditch, SOLID),
        ],
    }
}

/// A dry cave of 16 by 16 and six high, a block of rock over it, and the sea.
fn cave_under_the_sea() -> Shape {
    let mut tank = Tank::ground([18, 13, 18], 0);
    tank.make_all(|[x, y, z]| {
        let inside = (1..=16).contains(&x) && (1..=16).contains(&z);
        match y {
            2..=7 if inside => OPEN,
            ..=8 => SOLID,
            _ => STILL,
        }
    });
    let (hole, other) = ([8, 8, 8], [3, 8, 13]);
    Shape {
        name: "a cave under the sea",
        tank,
        edits: vec![
            vec![(hole, OPEN)],
            vec![(other, OPEN)],
            vec![([12, 1, 9], OPEN)],
            vec![(hole, SOLID)],
            vec![(other, SOLID)],
        ],
    }
}

/// A coast with a corner in it: the sea two deep where x is under 6 or z under 4.
fn shore_tank() -> Tank {
    let mut tank = Tank::ground([22, 5, 16], 0);
    tank.make_all(|[x, y, z]| match y {
        0 => SOLID,
        1 | 2 if x < 6 || z < 4 => STILL,
        1 | 2 => SOLID,
        _ => OPEN,
    });
    tank
}

fn shore() -> Shape {
    let row = |xs: std::ops::RangeInclusive<i32>, z: i32, code: u8| {
        xs.map(|x| ([x, 2, z], code)).collect::<Edits>()
    };
    let corner = |cells: &[(i32, i32)], code: u8| {
        let cells = cells.iter().map(|&(x, z)| ([x, 2, z], code));
        cells.collect::<Edits>()
    };
    Shape {
        name: "a shore",
        tank: shore_tank(),
        edits: vec![
            row(6..=6, 10, OPEN),
            row(7..=15, 10, OPEN),
            corner(&[(6, 4)], OPEN),
            corner(&[(7, 4), (8, 4), (6, 5), (7, 5), (6, 6), (8, 5)], OPEN),
            corner(&[(2, 8), (3, 8), (4, 8), (3, 9), (3, 7)], OPEN),
            corner(&[(7, 4), (6, 4)], SOLID),
            corner(&[(6, 6), (6, 7), (7, 5), (7, 6), (7, 7)], OPEN),
            row(5..=5, 10, SOLID),
        ],
    }
}

/// The 21 sources of a corner whose arms are eleven long.
fn an_l() -> Edits {
    let arms = (0..=10).flat_map(|i| [[i, 1, 0], [0, 1, i]]);
    let cells: BTreeSet<Cell> = arms.collect();
    cells.into_iter().map(|p| (p, SOURCE)).collect()
}

fn sources_in_an_l() -> Shape {
    Shape {
        name: "sources in an L",
        tank: Tank::ground([18, 4, 18], 1),
        edits: vec![
            an_l(),
            vec![([5, 1, 5], SOLID), ([0, 1, 0], SOLID)],
            vec![([3, 1, 3], OPEN), ([4, 1, 3], OPEN), ([10, 1, 4], OPEN)],
            vec![([10, 1, 10], OPEN), ([10, 0, 10], OPEN)],
        ],
    }
}

/// How many random volumes the tests of any world go through. To look further by
/// hand, `CUBARA_FLUID_VOLUMES=100000 cargo test -p cubara-world fluid`.
fn how_many() -> u64 {
    match std::env::var("CUBARA_FLUID_VOLUMES") {
        Ok(n) => n.parse().expect("a number of volumes"),
        Err(_) => 1_000,
    }
}

/// A random world at rest, and something done to it near its water: a stroke of
/// one to five cells dug, filled or poured. Four kinds in turn: rubble; storeys,
/// whose floors have holes and whose rooms have pillars; rubble that holds the
/// generator's own water, still and running; and a terraced coast, of a sea or of a pool.
fn volume(seed: u64) -> (Tank, Edits, Rng) {
    let rng = &mut Rng(seed.wrapping_mul(0xA24B_AED4_963E_E407) ^ 0xF1_01D5);
    let size = [20, 12, 20];
    let mut tank = Tank::ground(size, 0);
    let steps: Vec<i32> = (0..16).map(|_| rng.below(9) as i32).collect();
    for p in tank.cells() {
        let [x, y, z] = p;
        let of_rock = match seed % 4 {
            0 => 40,
            1 if y % 4 == 0 => 95,
            1 => 12,
            2 => 35,
            _ if y <= 1 + steps[(x / 5 + z / 5 * 4) as usize] => 100,
            _ => 1,
        };
        let code = if rng.percent(of_rock) {
            SOLID
        } else if seed % 4 == 3 && y <= 5 {
            [STILL, POOL][(seed / 4 % 2) as usize]
        } else if seed % 4 == 2 && rng.percent(5) {
            match rng.below(8) {
                7 => STILL,
                reach => river(reach as u8),
            }
        } else {
            OPEN
        };
        tank.make(p, code);
        if code == OPEN && rng.below(1000) < 15 {
            tank.put(p, SOURCE);
        }
    }
    let mut run = Run::new(&tank);
    run.ask_everything().settle();
    let tank = run.tank;

    // Somewhere near water, if a few tries find it.
    let mut at = [0; 3];
    for _ in 0..50 {
        at = [0, 1, 2].map(|i| rng.below(size[i] as usize) as i32);
        let near = |d: Cell| water(tank.cell(add(at, d)));
        if near([0; 3]) || near([0, 1, 0]) || DIRECTIONS.iter().any(|&[x, z]| near([x, 0, z])) {
            break;
        }
    }
    let code = match tank.cell(at) {
        SOLID if rng.percent(75) => OPEN,
        OPEN if rng.percent(50) => SOLID,
        code if water(code) => [OPEN, SOLID][rng.below(2)],
        _ => SOURCE,
    };
    let along = [[1, 0, 0], [0, 1, 0], [0, 0, 1]][rng.below(3)];
    let long = 1 + rng.below(5) as i32;
    let stroke = (0..long).map(|n| add(at, along.map(|a| a * n)));
    let edits = stroke
        .filter(|&p| tank.index(p).is_some())
        .map(|p| (p, code))
        .collect();
    (tank, edits, Rng(rng.draw()))
}

// ── The rule ────────────────────────────────────────────────────────────────

/// T2. By an off-by-one in [`feed`].
#[test]
fn a_source_on_flat_ground_spreads_seven_blocks() {
    let source = [10, 1, 10];
    let mut run = Run::new(&Tank::ground([21, 4, 21], 1));
    let settled = run.edit(&[(source, SOURCE)]).settle();
    for p in run.tank.cells() {
        let far = (p[0] - source[0]).abs() + (p[2] - source[2]).abs();
        let wanted = match (p[1], far) {
            (0, _) => SOLID,
            (1, 0) => SOURCE,
            (1, 1..=7) => flowing(far as u8),
            _ => OPEN,
        };
        assert_eq!(drawn(run.tank.cell(p)), drawn(wanted), "{p:?}");
    }
    assert_eq!(run.tank.count(water), 113);
    // A level a step, and one step more in which nobody changes.
    assert_eq!(settled.ticks, 8 * FLUID_TICK);
}

/// T3. By rule (b) left out, or a tie between drops settled for one of them.
#[test]
fn water_goes_to_a_pit_within_reach_and_nowhere_else() {
    let ground = Tank::ground([15, 4, 11], 2);
    let beside = |pits: &[Cell]| {
        let mut tank = ground.clone();
        for &pit in pits {
            tank.make(pit, OPEN);
        }
        settled(&tank, &[([3, 2, 5], SOURCE)])
    };
    let row = "...............";
    // Five away is the farthest it sees.
    let far = beside(&[[8, 1, 5]]);
    looks_like(
        far.plan(2),
        &[
            row,
            row,
            row,
            row,
            row,
            "...S12345......",
            row,
            row,
            row,
            row,
            row,
        ],
    );
    assert_eq!(drawn(far.cell([8, 1, 5])), 'v', "and it falls in");
    // Two that are as near get an arm each.
    looks_like(
        beside(&[[8, 1, 5], [3, 1, 10]]).plan(2),
        &[
            row,
            row,
            row,
            row,
            row,
            "...S12345......",
            "...1...........",
            "...2...........",
            "...3...........",
            "...4...........",
            "...5...........",
        ],
    );
    // The nearer of two gets it all.
    looks_like(
        beside(&[[6, 1, 5], [3, 1, 10]]).plan(2),
        &[
            row,
            row,
            row,
            row,
            row,
            "...S123........",
            row,
            row,
            row,
            row,
            row,
        ],
    );
    // One that lies aslant is reached every shortest way there is.
    looks_like(
        beside(&[[6, 1, 7]]).plan(2),
        &[
            row,
            row,
            row,
            row,
            row,
            "...S123........",
            "...1234........",
            "...2345........",
            row,
            row,
            row,
        ],
    );
    // Six away is out of the source's sight: it runs every way.
    assert_eq!(
        drawn(beside(&[[9, 1, 5]]).cell([3, 2, 4])),
        '1',
        "north of the source"
    );
}

/// T4. By too narrow a set of cells asked: a pit five away turns the source, and
/// the cells on its other side, six away, have to hear of it.
#[test]
fn a_pit_dug_beside_a_stream_turns_it() {
    let ground = Tank::ground([25, 5, 25], 2);
    let source = [12, 2, 12];
    let stream = settled(&ground, &[(source, SOURCE)]);
    for dx in -7..=7 {
        for dz in -7..=7 {
            let pit = [12 + dx, 1, 12 + dz];
            let mut dug_before = ground.clone();
            dug_before.put(pit, OPEN);
            let dug_before = settled(&dug_before, &[(source, SOURCE)]);
            let dug_after = settled(&stream, &[(pit, OPEN)]);
            assert!(
                dug_after == dug_before,
                "a pit at {dx}, {dz} dug after the stream:\n{}\n\nand before it:\n{}",
                dug_after.plan(2),
                dug_before.plan(2)
            );
            let filled = settled(&dug_after, &[(pit, SOLID)]);
            assert!(filled == stream, "and filled:\n{}", filled.plan(2));
        }
    }
}

/// T5. By flowing cells that keep each other alive.
#[test]
fn removing_the_source_drains_the_flow() {
    let ground = Tank::ground([21, 4, 21], 1);
    let mut run = Run::new(&ground);
    run.edit(&[([10, 1, 10], SOURCE)]).settle();
    let drained = run.edit(&[([10, 1, 10], OPEN)]).settle();
    assert!(run.tank == ground, "\n{}", run.tank.plan(1));
    assert!(drained.ticks <= 16 * FLUID_TICK, "{drained:?}");
}

/// T5 too: in a ring, water runs round to where it came from.
#[test]
fn two_sources_round_a_ring() {
    let Shape {
        mut tank, edits, ..
    } = ring();
    let mut cells = Vec::new();
    for edits in edits {
        tank = settled(&tank, &edits);
        cells.push(tank.count(water));
    }
    assert_eq!(cells, [15, 30, 15, 30, 15, 0]);
}

/// T16. By a distance counted through walls.
#[test]
fn a_gap_of_one_block_lets_the_right_levels_through() {
    let Shape { tank, edits, .. } = wall_with_a_gap();
    looks_like(
        settled(&tank, &edits[0]).plan(1),
        &[
            ".76567#......",
            "765456#......",
            "654345#......",
            "543234#......",
            "432123#......",
            "321S12#......",
            "432123#7.....",
            "543234567....",
            "654345#7.....",
            "765456#......",
            ".76567#......",
        ],
    );
}

/// T15. By moving water that spreads over standing water too, which lays a film on
/// the lake; and, for the source on the lake, by "no film" left out.
#[test]
fn a_fall_into_a_lake_ends_at_its_surface() {
    let mut lake = Tank::ground([13, 10, 13], 1);
    lake.make_all(|[_, y, _]| match y {
        0 => SOLID,
        1..=3 => STILL,
        _ => OPEN,
    });
    let poured = settled(&lake, &[([6, 8, 6], SOURCE)]);
    looks_like(
        poured.section(6),
        &[
            ".............",
            ".....1S1.....",
            ".....vvv.....",
            ".....vvv.....",
            ".....vvv.....",
            ".....vvv.....",
            "~~~~~~~~~~~~~",
            "~~~~~~~~~~~~~",
            "~~~~~~~~~~~~~",
            "#############",
        ],
    );
    assert_eq!(poured.count(moves), 4 + 5 * 4, "a cross of five columns");
    let on_it = settled(&lake, &[([6, 4, 6], SOURCE)]);
    assert_eq!(on_it.count(moves), 0, "\n{}", on_it.plan(4));
}

/// T17. By the reach table: water that a brook feeds is drawn no higher than the
/// brook, whatever it holds but a sixteenth.
#[test]
fn a_brook_never_stands_higher_beside_itself() {
    // Sixteenths of a block, by level: `docs/WATER_FLOW.md` §7.1.
    const DRAWN: [u8; 8] = [14, 12, 10, 9, 7, 5, 4, 2];
    for fill in 1..=16u8 {
        let reach = REACH[fill as usize];
        // A brook one block deep and one wide in its bed, and a cell dug beside it.
        let mut tank = Tank::ground([9, 4, 5], 2);
        tank.make_all(|[_, y, z]| match (y, z) {
            (1, 1) => river(reach),
            (..=1, _) => SOLID,
            _ => OPEN,
        });
        let dug = settled(&tank, &[([4, 1, 2], OPEN)]);
        let fed = dug.cell([4, 1, 2]);
        assert_eq!(fed, flowing(reach + 1), "{fill} sixteenths");
        let height = DRAWN[feed(fed) as usize];
        assert!(height <= fill || fill == 1, "{fill} beside {height}");
        // And no lower than it has to be: the table is a rule, not a taste.
        let first = (0..=6u8).find(|&level| DRAWN[level as usize] <= fill);
        assert_eq!(reach, first.unwrap_or(6), "{fill} sixteenths");
    }
}

/// `docs/WATER_FLOW.md` §4.4 and D5: a river's steps are at rest, and so is a fall
/// that has its curtain; and the curtain the generator is to make is what the rule
/// hangs in a bare one. By "no film" left out, or river cells that count as
/// sources.
#[test]
fn a_generated_fall_is_the_rules_own_state() {
    let made = river_tank(true);
    assert_eq!(made.unrest(), [] as [Cell; 0], "\n{}", made.section(5));
    let bare = river_tank(false);
    assert_ne!(bare.unrest(), [] as [Cell; 0], "a bare fall is not at rest");
    let mut run = Run::new(&bare);
    run.ask_everything().settle();
    looks_like(
        run.tank.section(5),
        &made.section(5).split('\n').collect::<Vec<_>>(),
    );
    assert!(run.tank.cell == made.cell);
}

/// T12. By healing that asks for two neighbours, or that does not count the river
/// one step up.
#[test]
fn a_dam_built_and_taken_out_leaves_the_river_as_generated() {
    // Level: it holds, and nothing else moves.
    let made = river_tank(true);
    let dam: Vec<Cell> = [17, 18]
        .into_iter()
        .flat_map(|y| (4..=6).flat_map(move |z| [[4, y, z], [5, y, z]]))
        .collect();
    let all = |cells: &[Cell], code: u8| cells.iter().map(|&p| (p, code)).collect::<Edits>();
    let dammed = settled(&made, &all(&dam, SOLID));
    assert_eq!(dammed.differ(), dam.len(), "\n{}", dammed.section(5));
    assert_eq!(settled(&dammed, &all(&dam, OPEN)), made);

    // A brook one block deep, a step in every column; dams one to three thick
    // and one to three high.
    let mut brook = Tank::ground([14, 19, 3], 0);
    brook.make_all(|[x, y, z]| match y - (15 - x) {
        ..=-1 => SOLID,
        0 if z == 1 => river((x % 7) as u8),
        0 | 1 if z != 1 => SOLID,
        _ => OPEN,
    });
    assert_eq!(brook.unrest(), [] as [Cell; 0]);
    for thick in 1..=3 {
        for high in 1..=3 {
            let dam: Vec<Cell> = (5..5 + thick)
                .flat_map(|x| (0..high).map(move |up| [x, 15 - x + up, 1]))
                .collect();
            let dammed = settled(&brook, &all(&dam, SOLID));
            let out = settled(&dammed, &all(&dam, OPEN));
            assert!(
                out == brook,
                "a dam {thick} thick and {high} high left:\n{}",
                out.section(1)
            );
        }
    }
}

/// T12 where a river's columns do not share a side at one height: a dam over any stretch
/// of a brook, its spring too, leaves nothing once it is taken out. By healing that does
/// not count a column a step up, one a step down, or one over a corner.
#[test]
fn a_brook_takes_its_bed_back_over_steps_and_corners() {
    let made = brook_tank();
    let water = brook();
    for from in 0..water.len() {
        for to in from + 1..=water.len() {
            if to - from == water.len() {
                continue;
            }
            for high in 1..=2 {
                let dam = water[from..to].iter();
                let dam = dam.flat_map(|&[x, y, z]| (0..high).map(move |up| [x, y + up, z]));
                let dam: Vec<Cell> = dam.collect();
                let all = |code: u8| dam.iter().map(|&p| (p, code)).collect::<Edits>();
                let dammed = settled(&made, &all(SOLID));
                let out = settled(&dammed, &all(OPEN));
                assert!(
                    out == made,
                    "a dam {high} high over {from}..{to} left {} cells:\n{}",
                    out.differ(),
                    out.plan(2)
                );
            }
        }
    }
}

/// And what a player walls off in a river stays dry, though he leaves the corners open and
/// goes no deeper than the top. By healing over a corner that the river has a way round, or
/// from the river that runs on under a wall or under the pit itself.
#[test]
fn a_pit_walled_off_in_a_river_stays_dry() {
    let mut wide = Tank::ground([11, 6, 11], 1);
    wide.make_all(|[_, y, _]| match y {
        0 => SOLID,
        1 | 2 => river(0),
        3 => river(2),
        _ => OPEN,
    });
    for (side, low) in (0..9).map(|k| (1 + k % 3, 1 + k / 3)) {
        let inside = 4..4 + side;
        let mut walls = Edits::new();
        let mut pit = Edits::new();
        for p in wide.cells().filter(|p| (low..=3).contains(&p[1])) {
            let [a, b] = [p[0], p[2]].map(|v| inside.contains(&v));
            let beside = |v: i32| v == 3 || v == 4 + side;
            if a && b {
                pit.push((p, SOLID));
            } else if a && beside(p[2]) || b && beside(p[0]) {
                walls.push((p, SOLID));
            }
        }
        let filled = settled(&wide, &[walls, pit.clone()].concat());
        pit.iter_mut().for_each(|(_, code)| *code = OPEN);
        let emptied = settled(&filled, &pit);
        for (p, _) in &pit {
            assert_eq!(
                emptied.cell(*p),
                OPEN,
                "{side} wide down to {low}:\n{}",
                emptied.plan(p[1])
            );
        }
        // A gap in the wall and it is river again.
        let leaked = settled(&emptied, &[([3, low, 4], OPEN)]);
        assert!(is_river(leaked.cell([4, low, 4])), "\n{}", leaked.plan(low));
    }
}

/// So does one on a step of a brook, where the river runs on a block lower under his wall;
/// and with the walls out again the brook is as it was.
#[test]
fn a_pit_walled_off_on_a_step_stays_dry() {
    let made = brook_tank();
    let mut under_a_wall = 0;
    for pit in brook() {
        let [x, y, z] = pit;
        let mut walls = Vec::new();
        for [dx, dz] in DIRECTIONS.into_iter().chain(CORNERS) {
            let at = |dy: i32| [x + dx, y + dy, z + dz];
            walls.extend(
                [at(0), at(1)]
                    .into_iter()
                    .filter(|&p| made.cell(p) != SOLID),
            );
            under_a_wall += (made.cell(at(0)) == OPEN && is_river(made.cell(at(-1)))) as u32;
        }
        let all = |code: u8| walls.iter().map(|&p| (p, code)).collect::<Edits>();
        let filled = settled(&made, &[all(SOLID), vec![(pit, SOLID)]].concat());
        let dug = settled(&filled, &[(pit, OPEN)]);
        assert_eq!(dug.cell(pit), OPEN, "{pit:?}:\n{}", dug.plan(y));
        let out = settled(&dug, &all(OPEN));
        assert!(out == made, "{pit:?}: {}\n{}", out.differ(), out.plan(y));
    }
    assert!(under_a_wall > 0, "no pit is on a step");
}

/// T13. By pinned water that the rule changes.
#[test]
fn a_lake_cannot_be_emptied_by_a_breach() {
    let lake = lake_on_stairs_tank();
    let held = lake.count(|code| code == STILL);
    assert_eq!(held, 7 * 7 * 3);
    let breach = [[8, 10, 6], [8, 9, 6], [9, 9, 6]];
    let breached = settled(&lake, &breach.map(|p| (p, OPEN)));
    assert_eq!(breached.count(|code| code == STILL), held);
    assert!(
        breached.cell([30, 4, 6]) != OPEN,
        "it runs down the stairs:\n{}",
        breached.section(6)
    );
    let closed = settled(&breached, &breach.map(|p| (p, SOLID)));
    assert_eq!(closed, lake, "and all of it drains");
}

/// T13. By the threshold of healing, or by not asking the cell that was emptied
/// itself.
#[test]
fn a_cell_taken_from_the_sea_comes_back() {
    let mut sea = Tank::ground([11, 7, 11], 1);
    sea.make_all(|[_, y, _]| match y {
        0 => SOLID,
        1..=5 => STILL,
        _ => OPEN,
    });
    let block = |x: i32, y: i32, z: i32| {
        let cells =
            (0..y).flat_map(move |b| (0..x).flat_map(move |a| (0..z).map(move |c| [a, b, c])));
        cells
            .map(|d| (add([3, 6 - y, 3], d), OPEN))
            .collect::<Edits>()
    };
    for (x, y, z) in [(1, 1, 1), (1, 5, 1), (3, 1, 3), (5, 5, 5), (1, 3, 5)] {
        let taken = block(x, y, z);
        let after = settled(&sea, &taken);
        assert!(after == sea, "{x} by {z}, {y} deep:\n{}", after.section(4));
    }
    let deep = settled(&sea, &[([5, 2, 5], OPEN)]);
    assert!(deep == sea, "one from the middle:\n{}", deep.section(5));
}

/// T13. By healing from one neighbour: the room would be sea for good at the
/// first leak.
#[test]
fn a_leak_into_an_underwater_room_goes_when_plugged() {
    // The sea, and in it a room that a player walled and emptied.
    let mut sea = Tank::ground([13, 9, 13], 1);
    sea.make_all(|[_, y, _]| if y == 0 { SOLID } else { STILL });
    let mut built = Edits::new();
    for p in sea.cells().filter(|p| (1..=5).contains(&p[1])) {
        let [x, y, z] = p;
        let (a, b) = ((x - 6).abs().max((z - 6).abs()), y);
        match (a, b) {
            (..=2, 2..=4) => built.push((p, OPEN)),
            (..=3, _) => built.push((p, SOLID)),
            _ => {}
        }
    }
    let dry = settled(&sea, &built);
    assert_eq!(dry.count(moves), 0);
    assert_eq!(dry.count(|code| code == OPEN), 5 * 5 * 3);
    for leak in [[9, 3, 6], [6, 5, 6], [9, 2, 8]] {
        let leaks = settled(&dry, &[(leak, OPEN)]);
        assert!(leaks.count(moves) > 15, "{leak:?}:\n{}", leaks.section(6));
        assert_eq!(
            leaks.count(standing),
            dry.count(standing),
            "{leak:?}: none of it stands"
        );
        assert_eq!(settled(&leaks, &[(leak, SOLID)]), dry, "{leak:?}");
    }
}

/// T14. By river cells that count for the two-source rule.
#[test]
fn a_river_never_makes_a_source() {
    let mut river = river_tank(true);
    // A rock in midstream: dug, its cells have the river on all four sides, where
    // a cell of the bank has it on one.
    for y in 17..=19 {
        river.make([3, y, 5], SOLID);
    }
    let mut touched = 0;
    for p in river.cells() {
        let round = DIRECTIONS.map(|[dx, dz]| add(p, [dx, 0, dz]));
        let mut near = round.iter().chain([&p]);
        if river.cell(p) == OPEN || !near.any(|&q| water(river.cell(q))) {
            continue;
        }
        touched += 1;
        let dug = settled(&river, &[(p, OPEN)]);
        assert_eq!(dug.count(|code| code == SOURCE), 0, "{p:?} dug");
        let back = settled(&dug, &[(p, river.cell(p))]);
        if !moves(river.cell(p)) {
            assert_eq!(back, river, "{p:?} put back");
        }
    }
    assert!(
        touched > 300,
        "only {touched} cells of the river and its bed"
    );
}

/// The same of a canyon's river that stands in pools, and **a block dug is a block of
/// water**: over the lower pool, in a corner of the higher one, nothing comes. By pools
/// that count for the two-source rule: then the higher one runs out over all of the lower.
#[test]
fn a_river_in_pools_makes_no_source_either() {
    let pools = pools_tank();
    let corners = |p: &Cell| {
        let higher = |[dx, dz]: &[i32; 2]| pools.cell(add(*p, [*dx, 0, *dz])) == POOL;
        pools.cell(*p) == OPEN && DIRECTIONS.iter().filter(|d| higher(d)).count() >= 2
    };
    let corners = pools.cells().filter(corners).count();
    assert!(corners >= 3, "{corners} corners of the higher pool");
    assert_eq!(pools.unrest(), [] as [Cell; 0], "the pools are not at rest");
    let (mut touched, mut filled) = (0, 0);
    for p in pools.cells() {
        let mut round = DIRECTIONS.map(|[dx, dz]| add(p, [dx, 0, dz])).to_vec();
        round.push(add(p, [0, 1, 0]));
        if pools.cell(p) != SOLID || !round.iter().any(|&q| water(pools.cell(q))) {
            continue;
        }
        touched += 1;
        let dug = settled(&pools, &[(p, OPEN)]);
        let mut others = dug.cells().filter(|&q| dug.cell(q) != pools.cell(q));
        assert_eq!(others.find(|&q| q != p), None, "{p:?} dug");
        // (Beside a ford the water runs to that, and past the ditch.)
        filled += usize::from(moves(dug.cell(p)));
        assert_eq!(settled(&dug, &[(p, SOLID)]), pools, "{p:?} put back");
    }
    assert!(
        touched > 250 && filled + 20 > touched,
        "only {touched} cells of the pools' bed and {filled} filled"
    );
}

/// T42. By a two-source rule that counts one neighbour, and by a claim about
/// trenches that is not the rule's.
#[test]
fn a_straight_trench_from_the_sea_makes_no_source() {
    for wide in 1..=3 {
        let trench: Edits = (6..=16)
            .flat_map(|x| (9..9 + wide).map(move |z| ([x, 2, z], OPEN)))
            .collect();
        let dug = settled(&shore_tank(), &trench);
        assert_eq!(dug.count(|code| code == SOURCE), 0);
        for z in 9..9 + wide {
            let row: String = (4..=17).map(|x| drawn(dug.cell([x, 2, z]))).collect();
            assert_eq!(row, "~~1234567....#", "{wide} wide, row {z}");
        }
    }
}

/// T42 too.
#[test]
fn a_dug_corner_of_the_shore_does() {
    let corner = settled(&shore_tank(), &[([6, 2, 4], OPEN)]);
    assert_eq!(drawn(corner.cell([6, 2, 4])), 'S');
    let bay: Edits = [(6, 5), (7, 4), (7, 5), (8, 4)]
        .iter()
        .map(|&(x, z)| ([x, 2, z], OPEN))
        .collect();
    let bay = settled(&corner, &bay);
    let row = |z: i32| -> String { (4..=10).map(|x| drawn(bay.cell([x, 2, z]))).collect() };
    assert_eq!(
        [row(3), row(4), row(5), row(6)],
        ["~~~~~~~", "~~SSS##", "~~SS###", "~~#####"]
    );
}

/// T40. By standing water under the budget of what moves: then how many sources a
/// corner grows depends on how much other water is about.
#[test]
fn the_budget_does_not_decide_how_many_sources_are_made() {
    for budget in [8, 64, 256] {
        let mut run = Run::with_budget(&Tank::ground([18, 4, 18], 1), budget);
        run.edit(&an_l());
        while run.now < 2 * FLUID_TICK {
            run.tick();
        }
        assert_eq!(run.now, 2 * FLUID_TICK);
        // By now the corner has made two more, which go on without it.
        run.edit(&[([1, 1, 1], SOLID)]).settle();
        let sources = run.tank.count(|code| code == SOURCE);
        assert_eq!(sources, 120, "a budget of {budget}");
    }
}

/// §12, choice 3: what each of the two rules beyond the core adds, seen by leaving
/// it out.
#[test]
fn each_rule_beyond_the_core_can_be_left_out() {
    let run = |rules: Rules, edits: &[(Cell, u8)]| {
        let mut tank = Tank::ground([25, 5, 25], 2);
        tank.rules = rules;
        settled(&tank, edits)
    };
    let to_a_pit = [([12, 2, 12], SOURCE), ([15, 1, 12], OPEN)];
    let no_edge = Rules {
        edge: false,
        ..Rules::GAME
    };
    assert_eq!(run(Rules::GAME, &to_a_pit).count(moves), 4);
    // Every way but on past the pit, where it falls.
    assert!(run(no_edge, &to_a_pit).count(moves) > 90);

    let corner = [
        ([12, 2, 12], SOURCE),
        ([13, 2, 12], SOURCE),
        ([12, 2, 13], SOURCE),
    ];
    let no_create = Rules {
        create: false,
        ..Rules::GAME
    };
    let sources = |rules| run(rules, &corner).count(|code| code == SOURCE);
    assert_eq!((sources(Rules::GAME), sources(no_create)), (4, 3));
}

// ── Any order, and rest ─────────────────────────────────────────────────────

/// Every random volume, over a few threads.
fn on_every_volume(check: impl Fn(String, &Tank, &Edits, &mut Rng) + Sync) {
    const WORKERS: u64 = 4;
    std::thread::scope(|scope| {
        for first in 0..WORKERS {
            let check = &check;
            scope.spawn(move || {
                for seed in (first..how_many()).step_by(WORKERS as usize) {
                    let (tank, edits, mut rng) = volume(seed);
                    check(format!("volume {seed}"), &tank, &edits, &mut rng);
                }
            });
        }
    });
}

/// T6. By a rule that reads moving water for what stands, or moving water below
/// for what moves: then who is asked first decides.
#[test]
fn one_settled_state() {
    let check = |name: String, rest: &Tank, edits: &Edits, rng: &mut Rng| {
        let wanted = settled(rest, edits);
        let mut slow = Run::with_budget(rest, 16);
        slow.edit(edits).settle();
        assert!(slow.tank == wanted, "{name}, 16 cells a tick");
        for order in 0..6 {
            let in_place = settled_in_place(rest, edits, rng);
            assert!(in_place == wanted, "{name}, in place, order {order}");
        }
    };
    let rng = &mut Rng(6);
    for (name, rest, edits) in disturbances() {
        check(name, &rest, &edits, rng);
    }
    on_every_volume(check);
}

/// T9. By any cell that reads one and is not asked when it changes.
#[test]
fn the_settled_state_is_a_fixed_point() {
    let check = |name: String, rest: &Tank, edits: &Edits, _: &mut Rng| {
        let after = settled(rest, edits);
        assert_eq!(after.unrest(), [] as [Cell; 0], "{name}, after {edits:?}");
    };
    for (name, rest, edits) in disturbances() {
        check(name, &rest, &edits, &mut Rng(9));
    }
    on_every_volume(check);
}

/// T11. By anything that goes round and round, and by a rule that needs longer than
/// §5 says it does.
#[test]
fn every_disturbance_settles_within_the_bound() {
    let check = |name: String, rest: &Tank, edits: &Edits, _: &mut Rng| {
        for budget in [FLUID_BUDGET, 16] {
            let all = Run::with_budget(rest, budget).edit(edits).settle();
            let steps = all.made + 9 * all.layers + 1;
            let bound = FLUID_TICK * steps as u64 + all.asked.div_ceil(budget) as u64;
            assert!(all.ticks <= bound, "{name}, {budget} a tick: {all:?}");
        }
    };
    for (name, rest, edits) in disturbances() {
        check(name, &rest, &edits, &mut Rng(11));
    }
    on_every_volume(check);
}

/// What the ground of `tank` and the water that stands in it make, worked out from
/// nothing else.
fn from_nothing(tank: &Tank) -> Tank {
    let mut run = Run::new(tank);
    for code in &mut run.tank.cell {
        if moves(*code) {
            *code = OPEN;
        }
    }
    run.ask_everything().settle();
    run.tank
}

/// Settles with, every third step, other chunks asleep; `between` those stretches
/// something may be done to it. Returns how many cells were parked.
fn with_naps(run: &mut Run, rng: &mut Rng, mut between: impl FnMut(&mut Run, &mut Rng)) -> usize {
    let mut parked = 0;
    for _ in 0..8 {
        let pattern = rng.draw();
        let awake = |chunk: ChunkCoord| {
            let [x, y, z] = [chunk.x, chunk.y, chunk.z].map(|c| c as u64);
            Rng(pattern ^ x ^ (y << 20) ^ (z << 40)).percent(50)
        };
        assert!(run.queue.wake(run.now, |chunk| awake(chunk).then_some(0)));
        let until = run.now + 3 * FLUID_TICK;
        while let Some(due) = run.queue.next_due().filter(|&due| due <= until) {
            run.now = due.max(run.now + 1);
            let stepped = step(&mut run.tank, &mut run.queue, run.now, run.budget, awake);
            for change in &stepped.changes {
                assert!(awake(chunk_of(change.at)), "{change:?} in a sleeping chunk");
            }
        }
        run.now = run.now.max(until);
        parked += run.queue.parked.len();
        between(run, rng);
    }
    assert!(run.queue.wake(run.now, |_| Some(0)));
    run.settle();
    parked
}

/// T8. By a parked cell that is lost, a write into a sleeping chunk, or a wake that
/// asks nothing.
#[test]
fn sleeping_chunks_end_in_the_same_state() {
    let parked = std::sync::atomic::AtomicUsize::new(0);
    let check = |patterns: usize, name: String, rest: &Tank, edits: &Edits, rng: &mut Rng| {
        // Chunk borders anywhere in it.
        let by = [0; 3].map(|_| rng.below(48) as i32 - 24);
        let rest = rest.moved(by);
        let edits: Edits = edits.iter().map(|&(p, code)| (add(p, by), code)).collect();
        let never_slept = settled(&rest, &edits);
        for pattern in 0..patterns {
            let mut run = Run::new(&rest);
            run.edit(&edits);
            let slept = with_naps(&mut run, rng, |_, _| {});
            assert!(run.tank == never_slept, "{name}, pattern {pattern}");
            parked.fetch_add(slept, std::sync::atomic::Ordering::Relaxed);

            // And with stones put into the moving water, and taken out, meanwhile.
            let mut run = Run::new(&rest);
            run.edit(&edits);
            let mut stones = Vec::new();
            with_naps(&mut run, rng, |run, rng| {
                let moving: Vec<Cell> = run
                    .tank
                    .cells()
                    .filter(|&p| moves(run.tank.cell(p)))
                    .collect();
                if !moving.is_empty() {
                    let at = moving[rng.below(moving.len())];
                    stones.push(at);
                    run.edit(&[(at, SOLID)]);
                }
                if stones.len() > 2 {
                    let at = stones.swap_remove(rng.below(stones.len()));
                    run.edit(&[(at, OPEN)]);
                }
            });
            let wanted = from_nothing(&run.tank);
            assert!(run.tank == wanted, "{name}, stones, pattern {pattern}");
        }
    };
    let rng = &mut Rng(8);
    for (name, rest, edits) in disturbances() {
        check(6, name, &rest, &edits, rng);
    }
    on_every_volume(|name, rest, edits, rng| check(2, name, rest, edits, rng));
    let parked = parked.into_inner();
    assert!(parked > 100_000, "only {parked} cells ever waited");
}

/// A tank whose cells are worked out in a random order over several threads, and
/// whose answers come as that order has them.
struct Jumbled<'a> {
    tank: &'a mut Tank,
    rng: &'a mut Rng,
    workers: usize,
}

impl FluidWorld for Jumbled<'_> {
    fn work_out(&mut self, stratum: Stratum, cells: &[(ChunkCoord, Cell)]) -> Vec<Change> {
        let mut cells = cells.to_vec();
        self.rng.shuffle(&mut cells);
        let share = cells.len().div_ceil(self.workers).max(1);
        let tank = &*self.tank;
        std::thread::scope(|scope| {
            let parts: Vec<_> = cells
                .chunks(share)
                .map(|part| {
                    let ask = |&(_, p): &(ChunkCoord, Cell)| stratum.ask(tank, p);
                    scope.spawn(move || part.iter().filter_map(ask).collect::<Vec<_>>())
                })
                .collect();
            parts
                .into_iter()
                .flat_map(|part| part.join().expect("a worker"))
                .collect()
        })
    }

    fn set(&mut self, p: Cell, code: u8) {
        self.tank.set(p, code);
    }
}

/// Every tick there is when the next of `edits` come at every third step, whether or
/// not the water of the last has settled.
fn log(tank: &Tank, edits: &[Edits], mut tick: impl FnMut(&mut Run) -> Stepped) -> Vec<Stepped> {
    let mut run = Run::with_budget(tank, 64);
    let mut log = Vec::new();
    for n in 0.. {
        assert!(n < 200, "it does not settle");
        match edits.get(n) {
            Some(edits) => {
                run.edit(edits);
            }
            None if run.queue.is_empty() => break,
            None => {}
        }
        let until = run.now + 3 * FLUID_TICK;
        while let Some(due) = run.queue.next_due() {
            let at = due.max(run.now + 1);
            if at >= until {
                break;
            }
            run.now = at;
            log.push(tick(&mut run));
        }
        run.now = until;
    }
    log
}

/// T7. By a cell that reads what another became on the same tick, or changes that
/// are applied as they come in.
#[test]
fn a_tick_is_a_function_of_the_states() {
    let rng = &mut Rng(7);
    let mut changed = 0;
    let step_now =
        |run: &mut Run| step(&mut run.tank, &mut run.queue, run.now, run.budget, |_| true);
    for Shape { name, tank, edits } in shapes() {
        let wanted = log(&tank, &edits, |run| {
            let mut before = run.tank.clone();
            let stepped = step_now(run);
            // What stands is written before anything asks what moves.
            let changes = stepped.changes.iter().copied();
            let (stood, moved): (Vec<Change>, _) = changes.partition(|c| standing(c.to));
            for (stratum, changes) in [(Stratum::Standing, stood), (Stratum::Moving, moved)] {
                for &change in &changes {
                    let asked = stratum.ask(&before, change.at);
                    assert_eq!(asked, Some(change), "{name}: a cell saw this very tick");
                }
                for change in changes {
                    before.set(change.at, change.to);
                }
            }
            stepped
        });
        changed += wanted.iter().map(|s| s.changes.len()).sum::<usize>();
        for workers in [1, 1, 2, 2, 8, 8] {
            let jumbled = log(&tank, &edits, |run| {
                let mut world = Jumbled {
                    tank: &mut run.tank,
                    rng,
                    workers,
                };
                step(&mut world, &mut run.queue, run.now, run.budget, |_| true)
            });
            assert!(jumbled == wanted, "{name}, over {workers} workers");
        }
    }
    assert!(changed > 1_000, "only {changed} cells changed");
}

// ── What is asked again ─────────────────────────────────────────────────────

/// A tank that writes down which cells are read.
struct Watched<'a> {
    tank: &'a Tank,
    read: RefCell<BTreeSet<Cell>>,
}

impl FluidView for Watched<'_> {
    fn cell(&self, p: Cell) -> u8 {
        self.read.borrow_mut().insert(p);
        self.tank.cell(p)
    }

    fn gen(&self, p: Cell) -> u8 {
        self.tank.gen(p)
    }

    fn rules(&self) -> Rules {
        self.tank.rules()
    }
}

/// The dependents of the cell at the origin: of what stands and of what moves.
fn asked_after(structural: bool) -> [BTreeSet<Cell>; 2] {
    let (mut standing, mut moving) = (BTreeSet::new(), BTreeSet::new());
    dependents(
        [0; 3],
        structural,
        |p| {
            moving.insert(p);
        },
        |p| {
            standing.insert(p);
        },
    );
    [standing, moving]
}

/// T10. By a radius, a layer or the cell itself left out of [`dependents`], and by
/// a rule that reads farther than it did; and it asks no cell in vain.
#[test]
fn the_dependents_cover_what_next_reads() {
    let mut read = [BTreeSet::new(), BTreeSet::new()];
    let volumes = (0..40).map(|seed| volume(seed).0);
    let shapes = disturbances().into_iter().map(|(_, rest, _)| rest);
    // Each as it is, and with the generator's water taken out: at rest no cell of a
    // river is left to heal, and nobody looks a step up or down or over a corner.
    let tanks = shapes.chain(volumes).flat_map(|tank| {
        let mut emptied = tank.clone();
        let water = emptied.cell.iter_mut().filter(|code| pinned(**code));
        water.for_each(|code| *code = OPEN);
        [tank, emptied]
    });
    for tank in tanks {
        for p in tank.cells() {
            for (stratum, read) in [Stratum::Standing, Stratum::Moving].iter().zip(&mut read) {
                let view = Watched {
                    tank: &tank,
                    read: RefCell::default(),
                };
                stratum.ask(&view, p);
                let cells = view.read.into_inner();
                read.extend(cells.into_iter().map(|q| add(p, q.map(|v| -v))));
            }
        }
    }
    let [standing, moving] = asked_after(true);
    assert_eq!((standing.len(), moving.len()), (26, 171));
    assert_eq!(read[0], standing, "of what stands");
    // Whoever is asked reads itself, which only says that it may move at all. An
    // edit is the one thing that changes that, and it asks the cell.
    assert_eq!(read[1], moving, "of what moves");
}

/// T10 for a change of moving water, which is read by fewer: whatever a cell holds
/// of it, no other cell of the box minds.
#[test]
fn moving_water_is_read_by_the_cell_below_and_the_four_beside() {
    let [standing, moving] = asked_after(false);
    assert_eq!((standing.len(), moving.len()), (0, 5));
    let mut minded = BTreeSet::new();
    for seed in 0..120 {
        let (mut tank, _, mut rng) = volume(seed);
        let mut free: Vec<Cell> = tank.cells().collect();
        free.retain(|&p| tank.cell(p) == OPEN || moves(tank.cell(p)));
        for _ in 0..10 {
            let at = free[rng.below(free.len())];
            let was = tank.cell(at);
            let to = [OPEN, FALLING, flowing(1 + rng.below(7) as u8)][rng.below(3)];
            assert!(!structural(was, to));
            let mut round = Vec::new();
            for dy in -2..=2 {
                for dx in -7..=7 {
                    for dz in -7..=7 {
                        round.push([dx, dy, dz]);
                    }
                }
            }
            let asked = |tank: &Tank| -> Vec<u8> {
                round.iter().map(|&d| next(tank, add(at, d))).collect()
            };
            let before = asked(&tank);
            tank.set(at, to);
            let after = asked(&tank);
            tank.set(at, was);
            for (d, (a, b)) in round.iter().zip(before.iter().zip(&after)) {
                if a != b {
                    minded.insert(*d);
                }
            }
        }
    }
    assert_eq!(minded, moving);
}

/// Which way water runs, by `docs/WATER_FLOW.md` §4.3 to the letter: a search in
/// each direction, never back through `n`.
fn four_searches(tank: &Tank, n: Cell) -> u8 {
    let enterable = |p: Cell| {
        let code = tank.cell(p);
        code != SOLID && !standing(code)
    };
    let beside = |p: Cell| DIRECTIONS.map(|[dx, dz]| add(p, [dx, 0, dz]));
    let farthest = SEARCH + 1;
    let mut cost = [i32::MAX; 4];
    for (cost, first) in cost.iter_mut().zip(beside(n)) {
        if !enterable(first) {
            continue;
        }
        *cost = farthest;
        let mut seen = BTreeSet::from([n, first]);
        let mut ring = vec![first];
        for steps in 0..=SEARCH {
            if ring.iter().any(|&p| tank.cell(add(p, [0, -1, 0])) != SOLID) {
                *cost = steps;
                break;
            }
            ring = ring.into_iter().flat_map(beside).collect();
            ring.retain(|&p| enterable(p) && seen.insert(p));
        }
    }
    let nearest = cost.into_iter().min().expect("four of them");
    let ways = (0..4).filter(|&k| cost[k] == nearest && nearest <= farthest);
    ways.map(|k| 1u8 << k).sum()
}

/// By a search that goes a step too far or too short, or that keeps one of the ways
/// to a drop two of them reach at once.
#[test]
fn one_search_answers_for_all_four_ways() {
    let mut seen = BTreeSet::new();
    let volumes = (0..200).map(|seed| volume(seed).0);
    let shapes = disturbances().into_iter().map(|(_, rest, _)| rest);
    for tank in shapes.chain(volumes) {
        for n in tank.cells().filter(|&n| tank.cell(n) != SOLID) {
            let wanted = four_searches(&tank, n);
            assert_eq!(spread_mask(&tank, n), wanted, "{n:?}");
            seen.insert(wanted);
        }
    }
    assert_eq!(seen.len(), 16, "every set of ways there is");
}

// ── The queue ───────────────────────────────────────────────────────────────

/// D11: a region of 25 by 21 by 25 chunks round each player, and nothing outside
/// it, wherever he stands.
#[test]
fn water_runs_in_the_region_round_a_player() {
    let at = ChunkCoord::new(-3, 5, 40);
    let mut near = 0;
    for x in -16..=10 {
        for y in -6..=16 {
            for z in 27..=53 {
                let chunk = ChunkCoord::new(x, y, z);
                let [dx, dy, dz] = [x - at.x, y - at.y, z - at.z];
                let inside = dx.abs() <= 12 && dy.abs() <= 10 && dz.abs() <= 12;
                let far = near_a_player(&[at], chunk);
                assert_eq!(far, inside.then_some(dx * dx + dy * dy + dz * dz));
                near += usize::from(far.is_some());
            }
        }
    }
    assert_eq!(near, 13_125);
    // The nearest of several counts, and nobody's region is nowhere.
    let other = ChunkCoord::new(0, 5, 40);
    let between = ChunkCoord::new(-1, 5, 40);
    assert_eq!(near_a_player(&[at, other], between), Some(1));
    assert_eq!(near_a_player(&[], at), None);
}

/// By a budget that is not kept, or one that lets the newest go first.
#[test]
fn a_tick_asks_the_oldest_and_no_more_than_the_budget() {
    let mut queue = FluidQueue::default();
    for n in 0..300 {
        // The later ones lie first in the order of positions.
        queue.ready.insert((15 + n as u64 / 100, [-n, 0, 0]));
        queue.standing.insert((15, [n, 0, 0]));
    }
    let all = |_| true;
    let taken = queue.take(Stratum::Moving, 17, 128, all);
    let mut xs: Vec<i32> = taken.iter().map(|(_, p)| -p[0]).collect();
    xs.sort_unstable();
    assert_eq!(
        xs[..100],
        (0..100).collect::<Vec<_>>()[..],
        "all of the oldest"
    );
    assert_eq!(xs.len(), 128);
    assert!(xs[100..].iter().all(|x| (100..200).contains(x)));
    assert_eq!(
        queue.take(Stratum::Moving, 15, 1000, all),
        [],
        "none is due"
    );
    assert_eq!(queue.take(Stratum::Moving, 17, 1000, all).len(), 172);
    // What stands is not under it.
    assert_eq!(
        queue.take(Stratum::Standing, 15, STANDING_CAP, all).len(),
        300
    );
    assert!(queue.is_empty());
}

/// By a wake that takes the chunks in another order than the nearest first, that
/// forgets what is over the cap, or that asks at once.
#[test]
fn waking_begins_with_the_nearest_chunk_and_keeps_to_the_cap() {
    let mut queue = FluidQueue::default();
    let chunk = |n: i32| ChunkCoord::new(n, 0, 0);
    let half = PARK_CAP as i32 / 2 + 100;
    for n in 0..4 {
        for cell in 0..half {
            let at = [n * 16 + cell % 16, cell / 16 % 16, cell / 256];
            queue.ready.insert((15, at));
        }
    }
    let waits = queue.ready.len();
    assert_eq!(waits, 4 * half as usize);
    // One tick parks no more than the cap, and the next goes on.
    assert_eq!(queue.take(Stratum::Moving, 15, 256, |_| false), []);
    assert_eq!(queue.parked.len(), PARK_CAP);
    for _ in 0..2 {
        assert_eq!(queue.take(Stratum::Moving, 15, 256, |_| false), []);
    }
    assert_eq!((queue.parked.len(), queue.ready.len()), (waits, 0));
    assert_eq!(queue.next_due(), None);
    assert!(!queue.is_empty(), "what is parked still waits");

    // Chunk 0 is out of reach, and 2 is the nearest.
    let near = |c: ChunkCoord| (c != chunk(0)).then_some((c.x - 2).abs());
    assert!(!queue.wake(100, near), "that was not all of them");
    assert_eq!(queue.next_due(), Some(100 + FLUID_TICK));
    let woken = |queue: &FluidQueue, n: i32| {
        let cells = queue.ready.iter();
        cells.filter(|&&(_, p)| chunk_of(p) == chunk(n)).count()
    };
    let half = half as usize;
    let of_each = [0, 1, 2, 3].map(|n| woken(&queue, n));
    assert_eq!(of_each, [0, PARK_CAP - half, half, 0]);
    assert!(queue.wake(101, near), "and that was the rest");
    let of_each = [0, 1, 2, 3].map(|n| woken(&queue, n));
    assert_eq!(of_each, [0, half, half, half]);
    assert_eq!(queue.parked.len(), half);
}
