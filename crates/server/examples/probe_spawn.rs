use cubara_server::Server;
fn main() {
    let mut s = Server::new();
    s.open(std::path::Path::new("cubara-nonexistent-spawn-fixture"));
    s.new_world(cubara_world::DEFAULT_SEED);
    let p = s.world_spawn().expect("a spawn");
    let b = |f: cubara_voxel::Fixed| f.to_f32().floor() as i32;
    let (x, z) = (b(p.x), b(p.z));
    println!(
        "SPAWN column {x},{z} feet {} surface {}",
        b(p.y),
        s.world.surface_height(x, z)
    );
    let ey = s.world.surface_height(x, z) + 2;
    let mut best: Option<(f64, (i32, i32))> = None;
    for (dx, dz) in [(1, 0), (0, 1), (-1, 0), (0, -1)] {
        let mut worst = f64::NEG_INFINITY;
        let mut d = 30;
        while d <= 2500 {
            let h = s.world.surface_height(x + dx * d, z + dz * d);
            worst = worst.max((h + 1 - ey) as f64 / d as f64);
            d += 16;
        }
        println!("  dir ({dx},{dz}): highest horizon angle {worst:.3}");
        if best.is_none_or(|b| worst < b.0) {
            best = Some((worst, (dx, dz)));
        }
    }
    let (_, (dx, dz)) = best.unwrap();
    println!("START: --stand {x},{z} --look {dx},-0.05,{dz}");
}
