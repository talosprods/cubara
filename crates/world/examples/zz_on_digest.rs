
/// Scratch: the trees and the chunks by rivers, ponds and a swamp, as hashes to hold beside
/// those of another commit.
#[test]
fn zz_on_digest() {
    let world = grown(crate::DEFAULT_SEED);
    let gen = &world.gen;
    let biomes = gen.surfaces().expect("a world of biomes").biomes();
    let land = |at: [i32; 2]| biomes.pick(&gen.air_over(at, 1).0);
    let hydro = Hydro::new(gen.maps().clone());
    let mut near = Near::default();
    let mut places: Vec<([i32; 2], BiomeId)> = Vec::new();
    for (i, j) in places::rings(2048, 12) {
        let corner = [i, j].map(f64::from);
        hydro.near_area(corner, corner.map(|v| v + 512.0), 0, &mut near);
        let mut points = near.pieces().flat_map(|(_, pts)| pts.iter().copied());
        let wet = |p: &PiecePoint| p.state == wet_state::WET && p.half_width >= 3.0;
        if let Some(p) = points.find(wet) {
            let at = [p.x, p.z].map(|v| v as i32);
            let of = land(at);
            if places.iter().filter(|p| p.1 == of).count() < 3 {
                places.push((at, of));
            }
        }
        if places.len() >= 18 {
            break;
        }
    }
    let ponds = oases(gen, 3).into_iter().map(|l| [l.x as i32, l.z as i32]);
    let swamp = places::heart_of_a_swamp(gen, 100).map(|(at, _)| at);
    for at in ponds.chain(swamp) {
        places.push((at, land(at)));
    }
    let fnv = |h: &mut u64, text: String| {
        for b in text.bytes() {
            *h = (*h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3);
        }
    };
    const SIZE: i32 = Chunk::SIZE as i32;
    for (at, of) in places {
        let tile = gen.tiled(at.map(|v| v - 128), at.map(|v| v + 128));
        let tile = tile.remembering();
        let [mut trees, mut chunks, mut nodes] = [0xcbf2_9ce4_8422_2325u64; 3];
        let mut count = 0;
        for square in squares_round(at, 96) {
            if let Some(t) = tile.tree_in_square(square) {
                count += 1;
                fnv(&mut trees, format!("{:?}", (t.x, t.z, t.base, t.height, t.look)));
            }
        }
        let ground = gen.surface_height(at[0], at[1]);
        let middle = ChunkCoord::from_block(at[0], ground, at[1]);
        for k in 0..18 {
            let (dx, dz, dy) = (k % 3 - 1, k / 3 % 3 - 1, k / 9);
            let origin = [middle.x + dx, middle.y + dy, middle.z + dz].map(|v| v * SIZE);
            fnv(&mut chunks, format!("{:?}", gen.generate(origin, 1, world.blocks)));
        }
        for level in 1..=3 {
            let w = 16 << level;
            let node = NodeKey::new(level, [at[0], ground, at[1]].map(|v| v.div_euclid(w)));
            for t in gen.node_trees(node, world.blocks) {
                fnv(&mut nodes, format!("{:?}", (t.x, t.z, t.base, t.height, t.look)));
            }
        }
        println!(
            "DIGEST {at:?} land {} trees {count} {trees:016x} chunks {chunks:016x} nodes {nodes:016x}",
            of.0
        );
    }
}
