//! Where the land has sunk into a cave, counted, and where to stand to look at it
//! (`docs/CAVES.md` §4.6, and §11, set 4).
//!
//! ```text
//! cargo run --release -p cubara-world --example sinkholes -- [x z]
//! ```
//!
//! First how many there are to a square kilometre round each of the gate's four eyes, and
//! what it costs to decide them and to ask for them (§7). Then the nearest to a place (the
//! origin), each with seven views as `--screenshot` wants to know them: from the slope's upper end,
//! from the rim beside it, half way down, out of the cave, from the air, and from so far
//! that the levels 1 and 2 draw it.

use std::hint::black_box;
use std::time::Instant;

use cubara_world::cracks::{Place, CELL};
use cubara_world::sinkholes::Sinkhole;
use cubara_world::{eyes, WorldGen, DEFAULT_SEED, SEA_LEVEL};

/// How high the eyes of a person are over the block he stands on.
const EYE: f64 = 1.62;
const BLOCK: i64 = 16;
/// How many to show.
const SHOWN: usize = 12;

/// The place and the way to look from it to another.
fn view(eye: [f64; 3], at: [f64; 3]) -> String {
    let to = [0, 1, 2].map(|a| at[a] - eye[a]);
    let far = to.iter().map(|v| v * v).sum::<f64>().sqrt();
    let [x, y, z] = to.map(|v| v / far);
    let [a, b, c] = eye;
    format!("--eye {a:.1},{b:.1},{c:.1} --look {x:.2},{y:.2},{z:.2}")
}

fn column(at: Place) -> [i32; 2] {
    at.map(|v| v.div_euclid(BLOCK) as i32)
}

/// So far over the ground of a place.
fn over(gen: &WorldGen, at: Place, up: f64) -> [f64; 3] {
    let [x, z] = column(at);
    let ground = f64::from(gen.column(x, z).top + 1);
    [f64::from(x) + 0.5, ground + up, f64::from(z) + 0.5]
}

fn views(gen: &WorldGen, hole: &Sinkhole) {
    let [x, z] = column(hole.mouth);
    let mouth = [
        f64::from(x) + 0.5,
        f64::from(hole.floor) + 2.5,
        f64::from(z) + 0.5,
    ];
    let ends = hole.slope_ends();
    let sunk = over(gen, hole.place(ends / 2, 0), 0.0);
    let from = |along: i64, aside: i64, up| over(gen, hole.place(along, aside), up);
    let rim = |aside: i64| {
        let is_out = |k: &i64| {
            let [x, z] = column(hole.place(ends / 3, aside * k * BLOCK));
            !gen.has_sunk(x, z)
        };
        (1..64).find(is_out).expect("a rim") * BLOCK * aside
    };
    let depth = gen.surface_height(x, z) - hole.floor;
    println!(
        "  mouth at {x},{},{z}, slope of {} blocks, {depth}",
        hole.floor,
        ends / BLOCK
    );
    println!("    ground {}", view(from(ends - 6 * BLOCK, 0, EYE), mouth));
    println!("    edge   {}", view(from(ends / 3, rim(1), EYE), mouth));
    println!("    down   {}", view(from(ends * 2 / 3, 0, EYE), mouth));
    // (In the cave's mouth, where the ground over it is not the floor.)
    let [x, z] = column(hole.place(-3 * BLOCK, 0));
    let inside = [x, hole.floor, z].map(f64::from);
    let inside = [inside[0] + 0.5, inside[1] + EYE, inside[2] + 0.5];
    println!("    out    {}", view(inside, from(ends, 0, 0.0)));
    println!(
        "    air    {}",
        view(from(ends + 25 * BLOCK, 20 * BLOCK, 38.0), sunk)
    );
    for (name, blocks, up) in [("one", 110, 110.0), ("two", 300, 160.0)] {
        let eye = from(ends + blocks * BLOCK, 60 * BLOCK, up);
        println!("    {name}    {}", view(eye, sunk));
    }
}

/// What the sinkholes cost once the maps are made: a node of the cracks, decided once,
/// and a chunk that asks which of them reach it.
fn costs(gen: &WorldGen) {
    const SIDE: i32 = 2_048;
    const CHUNKS: i32 = 20_000;
    // The same maps, and nothing decided yet.
    let gen = WorldGen::with_maps(gen.seed(), gen.maps().clone());
    let from = Instant::now();
    let holes = gen.sinkholes([-SIDE / 2; 2], [SIDE / 2 - 1; 2]).len();
    let decided = from.elapsed().as_secs_f64() * 1e6;
    let [a, b] = CELL.map(|v| (v / BLOCK) as f64);
    let nodes = f64::from(SIDE).powi(2) / (a * a + b * b);
    let from = Instant::now();
    let reached = (0..CHUNKS).filter(|k| {
        let min = [k * 389, k * 683].map(|v| (v % SIDE - SIDE / 2) & !15);
        !black_box(gen.sinkholes(min, min.map(|v| v + 15))).is_empty()
    });
    let reached = reached.count();
    let asked = from.elapsed().as_secs_f64() * 1e6 / f64::from(CHUNKS);
    println!(
        "cost: {:.0} us a node to decide it, once ({holes} of {nodes:.0} have one); {asked:.2} us for a chunk to ask, of which one in {} is reached",
        decided / nodes,
        CHUNKS as usize / reached.max(1),
    );
}

fn main() {
    let gen = WorldGen::new(DEFAULT_SEED);
    let l = eyes::resolve(&gen);
    let gate = [
        ("valley", [l.valley.x, l.valley.z]),
        ("pass", [l.pass.x, l.pass.z]),
        ("peak", [l.peak.x, l.peak.z]),
        ("flight", [0, 0]),
    ];
    let side = 4_096;
    for (name, [x, z]) in gate {
        let (min, max) = (
            [x - side / 2, z - side / 2],
            [x + side / 2 - 1, z + side / 2 - 1],
        );
        let from = Instant::now();
        let holes = gen.sinkholes(min, max);
        let is_in = |hole: &&Sinkhole| {
            let at = column(hole.mouth);
            (0..2).all(|a| (min[a]..=max[a]).contains(&at[a]))
        };
        let there = holes.iter().filter(is_in).count();
        let land = (0..4_096).filter(|k| {
            let at = [k % 64, k / 64].map(|v| v * 64);
            gen.surface_height(min[0] + at[0], min[1] + at[1]) >= SEA_LEVEL
        });
        let (km2, share) = (f64::from(side).powi(2) / 1e6, land.count() as f64 / 4_096.0);
        println!(
            "{name}: {there} in {km2:.0} km², {:.2} to a km² of land, in {:.0} ms",
            there as f64 / km2 / share,
            from.elapsed().as_secs_f64() * 1e3,
        );
    }
    costs(&gen);
    let asked: Vec<i32> = std::env::args().skip(1).flat_map(|v| v.parse()).collect();
    let place = <[i32; 2]>::try_from(asked).unwrap_or_default();
    let mut near = gen.sinkholes(place.map(|v| v - 3_000), place.map(|v| v + 3_000));
    let way = |at: [i32; 2]| [0, 1].map(|a| i64::from(at[a] - place[a]).pow(2));
    near.sort_by_key(|hole| way(column(hole.mouth)).iter().sum::<i64>());
    for hole in near.iter().take(SHOWN) {
        views(&gen, hole);
    }
}
