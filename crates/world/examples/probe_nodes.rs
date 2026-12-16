use cubara_voxel::ChunkCoord;
use cubara_world::node::{desired_nodes_3d, DEFAULT_RING_SCHEDULE};
use cubara_world::{WorldGen, SEA_LEVEL};
fn count(g: &WorldGen, x: i32, z: i32, eye_y: i32) -> (usize, usize) {
    let c = ChunkCoord::new(x.div_euclid(16), eye_y.div_euclid(16), z.div_euclid(16));
    let nodes = desired_nodes_3d(c, 2, DEFAULT_RING_SCHEDULE);
    let mut asked = 0;
    for n in &nodes {
        let o = n.world_origin();
        let size = 16 * n.extent_chunks();
        let hi = g
            .maps()
            .surface_bound([o[0], o[2]], [o[0] + size - 1, o[2] + size - 1])
            .1;
        let top = SEA_LEVEL + hi.div_euclid(256) + 1 + 20;
        if o[1] <= top {
            asked += 1;
        }
    }
    (nodes.len(), asked)
}
fn main() {
    let g = WorldGen::new(0x5EED_0000_C0FF_EE);
    for (name, x, z) in [
        ("land origin", 0, 0),
        ("land inland", 8000, -4000),
        ("coast", 22672, -22672),
        ("sea 3 km", 25700, -25700),
        ("deep sea", 38058, -38058),
    ] {
        for dy in [10, 60] {
            let (all, asked) = count(&g, x, z, SEA_LEVEL + dy);
            println!("{name:12} eye sea+{dy}: desired {all}, asked (not certainly sky) {asked}, surface {}", g.surface_height(x, z));
        }
    }
}
