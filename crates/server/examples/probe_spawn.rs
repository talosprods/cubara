use cubara_server::Server;
fn main() {
    let mut s = Server::new();
    s.open(std::path::Path::new("cubara-nonexistent-spawn-fixture"));
    s.new_world(cubara_world::DEFAULT_SEED);
    let t0 = std::time::Instant::now();
    let p = s.world_spawn().expect("a spawn");
    println!(
        "WORLD_SPAWN_COLD_MS {:.1}",
        t0.elapsed().as_secs_f64() * 1e3
    );
    let t1 = std::time::Instant::now();
    let _ = s.world_spawn();
    println!(
        "WORLD_SPAWN_WARM_MS {:.1}",
        t1.elapsed().as_secs_f64() * 1e3
    );
    let b = |f: cubara_voxel::Fixed| f.to_f32().floor() as i32;
    let (x, z) = (b(p.x), b(p.z));
    println!(
        "SPAWN column {x},{z} feet {} surface {}",
        b(p.y),
        s.world.surface_height(x, z)
    );
    // Toward the highest ground within 25 km.
    let mut best = (i32::MIN, (0.0f64, 0.0f64));
    let mut d = 250;
    while d <= 25_000 {
        for k in 0..72 {
            let a = k as f64 * std::f64::consts::TAU / 72.0;
            let (dx, dz) = (a.cos(), a.sin());
            let h = s
                .world
                .surface_height(x + (dx * d as f64) as i32, z + (dz * d as f64) as i32);
            if h > best.0 {
                best = (h, (dx, dz));
            }
        }
        d += 250;
    }
    let (dx, dz) = best.1;
    println!(
        "HIGHEST {} (start {})",
        best.0,
        s.world.surface_height(x, z)
    );
    println!("START: --stand {x},{z} --look {dx:.3},0.12,{dz:.3}");
}
