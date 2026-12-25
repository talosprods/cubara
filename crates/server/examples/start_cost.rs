//! Throwaway: what making a world and finding its start costs.
use cubara_server::Server;
fn main() {
    for seed in std::env::args().skip(1).map(|s| s.parse::<u64>().unwrap()) {
        let t = std::time::Instant::now();
        let mut s = Server::new();
        s.open(std::path::Path::new("cubara-nonexistent-spawn-fixture"));
        s.new_world(seed);
        let made = t.elapsed().as_millis();
        let at = s.world_spawn().expect("a start");
        let found = t.elapsed().as_millis();
        s.world_spawn();
        println!(
            "seed {seed}: new_world {made} ms, first world_spawn {} ms, asked again {} ms, at {:.0},{:.0},{:.0}",
            found - made, t.elapsed().as_millis() - found, at.x.to_f32(), at.y.to_f32(), at.z.to_f32()
        );
    }
}
