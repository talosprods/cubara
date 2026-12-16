use cubara_world::{WorldGen, SEA_LEVEL};
fn main() {
    let g = WorldGen::new(cubara_world::DEFAULT_SEED);
    let h = |x, z| g.surface_height(x, z);
    println!("origin {} (sea {})", h(0, 0), SEA_LEVEL);
    // coast direction scan: 8 directions out to 40 km
    for (name, dx, dz) in [
        ("E", 1, 0),
        ("W", -1, 0),
        ("S", 0, 1),
        ("N", 0, -1),
        ("SE", 1, 1),
        ("NE", 1, -1),
        ("SW", -1, 1),
        ("NW", -1, -1),
    ] {
        let mut first_sea = None;
        let mut maxh = i32::MIN;
        for k in 0..=200 {
            let (x, z) = (dx * k * 200, dz * k * 200);
            let v = h(x, z);
            maxh = maxh.max(v);
            if first_sea.is_none() && v < SEA_LEVEL {
                first_sea = Some(k * 200);
            }
        }
        println!(
            "{name}: first sea at {:?}, max height in 40 km {}",
            first_sea, maxh
        );
    }
}
