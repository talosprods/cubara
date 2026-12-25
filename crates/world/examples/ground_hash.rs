//! Scratch: against the maps' own plane, the ground of 1,000 columns on a river and
//! of columns far from every river line. Not committed.
use cubara_world::hydro::{Hydro, Near};
use cubara_world::map::maps::Maps;
use cubara_world::{WorldGen, DEFAULT_SEED, SEA_LEVEL};
fn main() {
    let gen = WorldGen::new(DEFAULT_SEED);
    let hydro = Hydro::new(gen.maps().clone());
    let _ = Maps::new;
    let mut near = Near::default();
    let (cx, cz) = (0.0f64, 0.0f64);
    hydro.near_area([cx - 1800.0, cz - 1800.0], [cx + 1800.0, cz + 1800.0], 0, &mut near);
    let (mut on, mut all) = (Vec::new(), Vec::new());
    for (_, pts) in near.pieces() {
        for p in pts {
            all.push((p.x, p.z));
            if p.state == 1 {
                on.push((p.x as i32, p.z as i32));
            }
        }
    }
    on.truncate(1000);
    let far: Vec<(i32, i32)> = (-40..40)
        .flat_map(|j| (-40..40).map(move |i| (i * 40, j * 40)))
        .filter(|&(x, z)| {
            all.iter()
                .all(|&(px, pz)| (px - f64::from(x)).hypot(pz - f64::from(z)) > 300.0)
        })
        .take(1000)
        .collect();
    for (name, set) in [("river", &on), ("far", &far)] {
        let (mut same, mut lower, mut higher, mut wet) = (0, 0, 0, 0);
        for &(x, z) in set.iter() {
            let plane = SEA_LEVEL + gen.maps().ground(x, z).div_euclid(256);
            let c = gen.column(x, z);
            match c.surface.cmp(&plane) {
                std::cmp::Ordering::Equal => same += 1,
                std::cmp::Ordering::Less => lower += 1,
                std::cmp::Ordering::Greater => higher += 1,
            }
            wet += c.water_top.is_some() as u32;
        }
        println!("{name}: {} columns: {same} the maps' own ground, {lower} lower, {higher} higher, {wet} with water", set.len());
    }
}
