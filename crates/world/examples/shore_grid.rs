//! A tool of the pictures, not for main: a text map of the columns round a place.
use cubara_world::WorldGen;
fn main() {
    let a: Vec<i64> = std::env::args()
        .skip(1)
        .map(|v| v.parse().unwrap())
        .collect();
    let (seed, cx, cz, half, lake) = (
        a[0] as u64,
        a[1] as i32,
        a[2] as i32,
        a[3] as i32,
        a[4] as i32,
    );
    let gen = WorldGen::new(seed);
    for z in (cz - half..=cz + half).rev() {
        let mut line = String::new();
        for x in cx - half..=cx + half {
            let c = gen.column(x, z);
            let ch = match c.water_top {
                Some(t) if c.flow != 0 => {
                    let d = lake - t;
                    if d < 0 {
                        '+'
                    } else {
                        char::from_digit(d.min(9) as u32, 10).unwrap()
                    }
                }
                Some(t) if t == lake => '~',
                Some(_) => 's',
                None => {
                    let d = c.top - lake;
                    if d <= 0 {
                        '.'
                    } else if d <= 2 {
                        ':'
                    } else if d <= 5 {
                        '#'
                    } else {
                        '^'
                    }
                }
            };
            line.push(ch);
        }
        println!("{z:8} {line}");
    }
}
