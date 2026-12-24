//! **Rock that winds changes little as a far patch is swapped for the four finer ones
//! over it** (`docs/ROCK_LAYERS.md` §3 and §7, PR 5): each quad shows the bed its
//! middle hits, so a swap deals the colours of a slope anew, and the fade into the mean
//! of all rock takes that away with the distance -- by the distance alone, so that both
//! levels of a swap are faded alike.

use std::collections::BTreeMap;

use cubara_render::aggregate::face_light;
use cubara_render::far::{face_colour, ground_materials};
use cubara_render::FarFace;
use cubara_world::far::{self, FaceDir, PatchKey, PATCH_QUADS};
use cubara_world::map::maps::Maps;
use cubara_world::{maps_seed, places, WorldGen, SOIL_DEPTH};
use glam::Vec3;

use super::harness::{
    measure_far, measure_voxels, Faces, Footprint, Measure, Setup, DIRECTIONS, FOOTPRINT, STONE,
};

/// Blocks along a side of the squares two levels are compared over: four quads of the
/// finer, two of the coarser, and one of the widest.
const TILE: i64 = 64;

/// The colour of the rock in each tile, `distance` blocks from the eye, of the patch
/// `whole` drawn with patches of `level`: by the area of the faces and their share of
/// stone.
fn tiles(gen: &WorldGen, whole: PatchKey, level: u32, distance: f32) -> BTreeMap<[i64; 2], Vec3> {
    let materials = ground_materials(SOIL_DEPTH as f32);
    let mut sums: BTreeMap<[i64; 2], (Vec3, f32)> = BTreeMap::new();
    let n = 1 << (whole.level - level);
    for (i, j) in (0..n).flat_map(|j| (0..n).map(move |i| (i, j))) {
        let key = PatchKey::new(level, whole.x * n + i, whole.z * n + j);
        far::prepare(gen, key);
        let patch = far::generate(gen, key);
        let q = key.quad();
        let [ox, oz] = key.origin();
        for (face, drawn) in patch.faces.iter().zip(super::far_faces(&patch.faces)) {
            if face.rock == 0 {
                continue;
            }
            let across = i64::from((face.i1 - face.i0).max(face.j1 - face.j0)) * q;
            let high = match face.dir {
                FaceDir::Top => i64::from(face.j1 - face.j0) * q,
                _ => i64::from(face.rise),
            };
            let stone = 1.0 - f32::from(face.mix[0]) / 255.0 - f32::from(face.mix[1]) / 255.0;
            let weight = (across * high) as f32 * stone;
            let bare = FarFace {
                mix: [0, 0],
                ..drawn
            };
            let at = |o: i64, k: u8| {
                let k = i64::from(k).min(PATCH_QUADS as i64 - 1);
                (o + k * q).div_euclid(TILE)
            };
            let sum = sums.entry([at(ox, face.i0), at(oz, face.j0)]).or_default();
            sum.0 += face_colour(&materials, &bare, distance) * weight;
            sum.1 += weight;
        }
    }
    let seen = sums.into_iter().filter(|(_, (_, weight))| *weight > 256.0);
    seen.map(|(at, (sum, weight))| (at, sum / weight)).collect()
}

/// How far apart two colours are, in steps of 255 of their brightest difference.
fn steps(a: Vec3, b: Vec3) -> f32 {
    let srgb = |c: Vec3| c.powf(1.0 / 2.2) * 255.0;
    (srgb(a) - srgb(b)).abs().max_element()
}

#[test]
fn a_swap_changes_winding_rock_little() {
    let gen = WorldGen::with_maps(1000, Maps::with_layers(maps_seed(1000)));
    let (x, z) = places::steep_place(&gen, 128, 40).expect("the seed has relief");
    let whole = PatchKey::containing(6, i64::from(x), i64::from(z));
    let mean = |c: &BTreeMap<[i64; 2], Vec3>| c.values().sum::<Vec3>() / c.len() as f32;
    for (fine, coarse) in [(4, 5), (5, 6)] {
        let mut near = 0.0;
        for distance in [300.0, 600.0, 1_200.0, 1_600.0] {
            let [a, b] = [fine, coarse].map(|level| tiles(&gen, whole, level, distance));
            let both: Vec<f32> = a
                .iter()
                .filter_map(|(at, &a)| Some(steps(a, *b.get(at)?)))
                .collect();
            assert!(both.len() > 100, "{} tiles of rock", both.len());
            let tile = both.iter().sum::<f32>() / both.len() as f32;
            let slope = steps(mean(&a), mean(&b));
            eprintln!(
                "quads of {} for {}, {distance} blocks away: a tile changes {tile:.1} steps, the slope {slope:.1}",
                1 << fine,
                1 << coarse
            );
            assert!(slope < 6.0, "the slope changes colour: {slope} steps");
            if distance == 300.0 {
                near = tile;
            }
            if distance == 1_200.0 {
                assert!(tile < 0.45 * near, "{tile} steps a tile, {near} near by");
            }
            if distance == 1_600.0 {
                assert!(tile < 0.01, "{tile} steps where all is the mean");
            }
        }
    }
}

/// The colour of all the rock a measurement counts, before its light.
fn rock_of(setup: &Setup, faces: &Faces) -> Vec3 {
    let mut sum = Vec3::ZERO;
    let mut area = 0.0;
    for (d, face) in DIRECTIONS.iter().enumerate() {
        let light = face_light(Vec3::from(face.normal()), &setup.lighting);
        sum += Vec3::from(faces.lit[d].map(|v| v as f32)) / light;
        area += faces.material[d][STONE] as f32;
    }
    sum / area
}

/// **A slope of layers has one colour at every level** (the owner's word on colours that
/// shift between detail levels, #492): the rock of a slope 192 blocks wide, all of it
/// together, in the voxels of level 0, in each coarse level and in the far terrain's
/// narrowest quads, near by, where nothing fades. Each level shows fewer of the beds'
/// edges than the one before, and none may lean to one of the rocks for it.
#[test]
fn a_slope_of_layers_has_one_colour_at_every_level() {
    let setup = Setup::of_rock(1000);
    let (x, z) = places::steep_place(&setup.gen, 128, 40).expect("the seed has relief");
    let corner = |v: i32, k: i32| (v.div_euclid(FOOTPRINT) + k - 1) * FOOTPRINT;
    let slope: Vec<Footprint> = (0..9)
        .map(|k| Footprint {
            x0: corner(x, k % 3),
            z0: corner(z, k / 3),
        })
        .collect();
    let rock = |measure: &dyn Fn(Footprint) -> Measure| {
        let mut all = Faces::default();
        for &fp in &slope {
            all.add(&measure(fp).faces);
        }
        let stone: f64 = all.material.iter().map(|m| m[STONE]).sum();
        (rock_of(&setup, &all), stone)
    };
    let (own, bare) = rock(&|fp| measure_voxels(&setup, fp, 0));
    assert!(bare > 5_000.0, "{bare} blocks of bare rock");
    let voxels = (1..=3).map(|level| {
        let got = rock(&|fp| measure_voxels(&setup, fp, level));
        (format!("voxels of {}", 1 << level), got)
    });
    let far = (3..=5).map(|level| {
        let got = rock(&|fp| measure_far(&setup, fp, level));
        (format!("far quads of {}", 1 << level), got)
    });
    let levels: Vec<_> = voxels.chain(far).collect();
    eprintln!("level 0 has {bare:.0} blocks of bare rock, in {own}");
    for (name, (colour, stone)) in &levels {
        let off = steps(own, *colour);
        eprintln!("{name}: {stone:.0} blocks of rock, {off:.1} steps from level 0");
    }
    for (name, (colour, _)) in &levels {
        assert!(steps(own, *colour) < 12.0, "{name}: {colour} against {own}");
    }
}
