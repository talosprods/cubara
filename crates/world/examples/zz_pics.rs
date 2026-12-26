//! Scratch: finds places by rule and takes their pictures. `zz_pics <out dir> <name>...`
use std::path::Path;
use std::process::Command;
use std::sync::Arc;

use cubara_voxel::BlockRegistry;
use cubara_world::biome::Surfaces;
use cubara_world::places::{self, Eye};
use cubara_world::WorldGen;

fn main() {
    let mut args = std::env::args().skip(1);
    let out = args.next().expect("a folder");
    let wanted: Vec<String> = args.collect();
    std::fs::create_dir_all(&out).unwrap();
    let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    let blocks = BlockRegistry::load(&assets.join("blocks")).expect("assets/blocks");
    let surfaces = Surfaces::load(&assets, &blocks).expect("surfaces");
    let gen = WorldGen::new(cubara_world::DEFAULT_SEED).with_biomes(Arc::new(surfaces));
    let any = |of: &str| wanted.iter().any(|w| w.starts_with(of));
    let mut eyes: Vec<(String, Eye)> = Vec::new();
    let since = std::time::Instant::now();
    if any("river") {
        if let Some(eye) = places::desert_river(&gen) {
            eyes.push(("river".into(), eye));
            let mut high = eye;
            high.at[1] += 400.0;
            high.look[1] -= 60.0;
            eyes.push(("river_air".into(), high));
        }
        println!("river: {:?}", since.elapsed());
    }
    if any("oasis") {
        if let Some([dune, air]) = places::oasis(&gen) {
            eyes.push(("oasis".into(), dune));
            eyes.push(("oasis_air".into(), air));
        }
        println!("oasis: {:?}", since.elapsed());
    }
    if any("swamp") {
        if let Some([inside, hill]) = places::swamp(&gen) {
            eyes.push(("swamp".into(), inside));
            eyes.push(("swamp_hill".into(), hill));
        }
        println!("swamp: {:?}", since.elapsed());
    }
    for (name, eye) in &eyes {
        println!("{name}: {eye:?} sees {:?}", eye.sees(&gen, 400.0));
    }
    let shots: Vec<_> = eyes.iter().filter(|(name, _)| wanted.contains(name)).collect();
    for two in shots.chunks(2) {
        let running: Vec<_> = two
            .iter()
            .map(|(name, eye)| {
                let three = |v: [f64; 3]| v.map(|v| format!("{v:.2}")).join(",");
                Command::new("cargo")
                    .args(["run", "-q", "-p", "cubara", "--", "--biomes", "on", "--time", "11:00"])
                    .args(["--size", "1440x810", "--radius", "20", "--eye", &three(eye.at)])
                    .args(["--look", &three(eye.look.map(f64::from))])
                    .args(["--screenshot", &format!("{out}/{name}.png")])
                    .spawn()
                    .expect("cargo")
            })
            .collect();
        for mut shot in running {
            println!("{:?} after {:?}", shot.wait(), since.elapsed());
        }
    }
}
