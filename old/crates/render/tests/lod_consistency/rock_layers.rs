//! **A slope of rock in layers has one colour at every level** (`docs/ROCK_LAYERS.md` §3
//! and §7, PR 5): in the voxels near by, in the coarse ones and in the far terrain.

use cubara_render::aggregate::face_light;
use cubara_world::World;
use glam::Vec3;

use super::harness::{
    measure_far, measure_voxels, Faces, Footprint, Measure, Setup, DIRECTIONS, FOOTPRINT, STONE,
};

/// How far apart two colours are, in steps of 255 of their brightest difference.
fn steps(a: Vec3, b: Vec3) -> f32 {
    let srgb = |c: Vec3| c.powf(1.0 / 2.2) * 255.0;
    (srgb(a) - srgb(b)).abs().max_element()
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
/// shift between detail levels, #492): the bare rock of a canyon's wall, 192 blocks of
/// it, in the voxels of level 0, in each coarse level and in the far terrain's narrowest
/// quads. A coarse block shows one bed of the several it covers and a far wall the mean
/// of its own, and neither may lean to one of the rocks for it.
#[test]
fn a_slope_of_layers_has_one_colour_at_every_level() {
    let setup = Setup::of_rock(World::new().seed());
    // Half way between the rim and the floor that `rock_layers_canyon` looks at.
    let (x, z) = (108_977, 29_722);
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
            // With what the harness counts apart, over ground a cave has opened: a wall
            // of rock is one there as well, and a wide quad nearly always holds some.
            let measured = measure(fp);
            all.add(&measured.faces);
            all.add(&measured.cave);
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
