//! Scratch: the nodes round an eye with no river line within 300 blocks, as lines
//! `level x y z` of the node keys. Not committed.
use cubara_voxel::ChunkCoord;
use cubara_world::hydro::{Hydro, Near};
use cubara_world::map::maps::Maps;
use cubara_world::node::{desired_nodes_3d, schedule_for_radius};
use cubara_world::DEFAULT_SEED;
fn main() {
    let a: Vec<i32> = std::env::args()
        .skip(1)
        .map(|v| v.parse().unwrap())
        .collect();
    let (ex, ez) = (a[0], a[1]);
    let hydro = Hydro::new(Maps::new(DEFAULT_SEED));
    let mut near = Near::default();
    let eye = ChunkCoord::from_block(ex, 40, ez);
    let (mut dry, mut all) = (0, 0);
    for n in desired_nodes_3d(eye, 2, &schedule_for_radius(64)) {
        if n.level != 0 && n.level != 3 {
            continue;
        }
        all += 1;
        let o = n.world_origin();
        let w = n.extent_chunks() * 16;
        hydro.near_area(
            [f64::from(o[0] - 300), f64::from(o[2] - 300)],
            [f64::from(o[0] + w + 300), f64::from(o[2] + w + 300)],
            0,
            &mut near,
        );
        if near.pieces().next().is_none() {
            dry += 1;
            println!("{} {} {} {}", n.level, n.pos[0], n.pos[1], n.pos[2]);
        }
    }
    eprintln!("{dry} of {all} nodes of levels 0 and 3 are dry");
}
