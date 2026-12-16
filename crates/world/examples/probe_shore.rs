use cubara_world::{WorldGen, SEA_LEVEL};
fn main() {
    for seed in [99u64, 1, 0xCAFE] {
        let g = WorldGen::new(seed);
        let sea = |x: i32, z: i32| g.maps().land_field(x as f64, z as f64).0 < 0.0;
        let mut found = None;
        'o: for ring in 0..=160i32 {
            for lz in -ring..=ring { for lx in -ring..=ring {
                if lx.abs().max(lz.abs()) != ring { continue; }
                if sea(lx * 512, lz * 512) { found = Some((lx * 512, lz * 512)); break 'o; }
            }}
        }
        let (x, z) = found.unwrap();
        println!("seed {seed:#x}: first sea (field) at ({x}, {z}); field {:?}; surface {}", g.maps().land_field(x as f64, z as f64), g.surface_height(x, z));
        for d in [0, 16, 64, 256, 512] {
            let len = (x as f64).hypot(z as f64);
            let (px, pz) = (x - (x as f64 / len * d as f64) as i32, z - (z as f64 / len * d as f64) as i32);
            println!("   back {d}: field {:.4} surface {} (sea level {})", g.maps().land_field(px as f64, pz as f64).0, g.surface_height(px, pz), SEA_LEVEL);
        }
    }
}
