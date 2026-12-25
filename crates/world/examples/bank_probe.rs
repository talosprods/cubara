//! A tool of the pictures, not for main: a map of the columns round a place against a level.
//! args: seed x0 x1 z0 z1 level
use cubara_world::hydro::{lake_top, Hydro};
use cubara_world::WorldGen;
fn main() {
    let a: Vec<i64> = std::env::args()
        .skip(1)
        .map(|v| v.parse().unwrap())
        .collect();
    let (seed, x0, x1, z0, z1, lv) = (
        a[0] as u64,
        a[1] as i32,
        a[2] as i32,
        a[3] as i32,
        a[4] as i32,
        a[5] as i32,
    );
    if a.len() > 6 {
        // time: the columns of every chunk of the box, each chunk from its own tile, three rounds
        let g = WorldGen::new(seed);
        for round in 0..4 {
            let t = std::time::Instant::now();
            let (mut n, mut sum) = (0, 0i64);
            for cz in z0.div_euclid(16)..=z1.div_euclid(16) {
                for cx in x0.div_euclid(16)..=x1.div_euclid(16) {
                    let (x, z) = (cx * 16, cz * 16);
                    let tile = g.tiled([x - 1, z - 1], [x + 16, z + 16]).remembering();
                    for k in 0..18 * 18 {
                        let c = tile.column(x - 1 + k % 18, z - 1 + k / 18);
                        sum += i64::from(c.top) + i64::from(c.water_top.unwrap_or(0));
                    }
                    n += 1;
                }
            }
            println!(
                "round {round}: {n} chunks, {:.1} us a chunk (sum {sum})",
                t.elapsed().as_secs_f64() * 1e6 / f64::from(n)
            );
        }
        return;
    }
    let gen = WorldGen::new(seed).tiled([x0 - 2, z0 - 2], [x1 + 2, z1 + 2]);
    let hydro = Hydro::new(gen.maps().clone());
    let near = hydro.near(f64::from((x0 + x1) / 2), f64::from((z0 + z1) / 2), 200.0);
    for l in near.lakes() {
        println!(
            "LAKE x {:.1} z {:.1} r {:.1} top {:?} dry {} level {} id {:x}",
            l.x,
            l.z,
            l.r,
            lake_top(l).map(|t| f64::from(t) / 256.0),
            l.dry,
            l.level,
            l.id
        );
    }
    for (p, pts) in near.pieces() {
        println!(
            "PIECE level {} node {},{} arm {}",
            p.level, p.gx, p.gz, p.arm
        );
        for q in pts {
            println!(
                "   ({:.1}, {:.1}) bed {:.2} state {} hw {:.1} sdf {:?}",
                q.x,
                q.z,
                f64::from(q.bed) / 256.0,
                q.state,
                q.half_width,
                near.lakes()
                    .iter()
                    .map(|l| (l.sdf(q.x, q.z) * 100.0).round() / 100.0)
                    .collect::<Vec<_>>()
            );
        }
    }
    println!("one char a column, z downwards from {z1} to {z0}, x {x0}..{x1}. still water: ~ at the level, ^ over it, v under it; river a..z = 0..25 under the level, A = over; dry: . at or over the level, 1-9 under (9 = more); a pit a cave opened: * (more than a block under), + (else)");
    for z in (z0..=z1).rev() {
        let mut line = String::new();
        for x in x0..=x1 {
            let c = gen.column(x, z);
            line.push(match c.water_top {
                Some(w) if c.flow != 0 => {
                    if w > lv {
                        'A'
                    } else {
                        char::from(b'a' + (lv - w).min(25) as u8)
                    }
                }
                Some(w) => {
                    if w == lv {
                        '~'
                    } else if w > lv {
                        '^'
                    } else {
                        'v'
                    }
                }
                None if c.top < c.surface => {
                    if c.top < lv - 1 {
                        '*'
                    } else {
                        '+'
                    }
                }
                None => {
                    let d = lv - c.top;
                    if d <= 0 {
                        '.'
                    } else {
                        char::from_digit(d.min(9) as u32, 10).unwrap()
                    }
                }
            });
        }
        println!("{z:8} {line}");
    }
}
