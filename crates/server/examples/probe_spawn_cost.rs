use cubara_server::Server;
fn census(s: &Server) -> String {
    let c = s.world.maps().census();
    format!("regions per level {:?}", c.map(|(n, _)| n))
}
fn main() {
    let mode = std::env::args().nth(1).unwrap_or_default();
    let t0 = std::time::Instant::now();
    let mut s = Server::new();
    s.open(std::path::Path::new("cubara-nonexistent-spawn-fixture"));
    s.new_world(cubara_world::DEFAULT_SEED);
    println!(
        "setup {:.1} ms, {}",
        t0.elapsed().as_secs_f64() * 1e3,
        census(&s)
    );
    let t = std::time::Instant::now();
    if mode == "new" {
        let p = s.world_spawn().expect("a spawn");
        println!(
            "NEW world_spawn {:.1} ms at {:.0},{:.0}; {}",
            t.elapsed().as_secs_f64() * 1e3,
            p.x.to_f32(),
            p.z.to_f32(),
            census(&s)
        );
    } else {
        // The old rule: the nearest land in 256-block rings, one column.
        let mut found = None;
        'o: for ring in 0..=256i32 {
            for lz in -ring..=ring {
                for lx in -ring..=ring {
                    if lx.abs().max(lz.abs()) != ring {
                        continue;
                    }
                    let (x, z) = (lx * 256, lz * 256);
                    if s.world.surface_height(x, z) >= cubara_world::SEA_LEVEL + 2 {
                        found = Some((x, z));
                        break 'o;
                    }
                }
            }
        }
        println!(
            "OLD first dry land {found:?} {:.1} ms; {}",
            t.elapsed().as_secs_f64() * 1e3,
            census(&s)
        );
    }
}
