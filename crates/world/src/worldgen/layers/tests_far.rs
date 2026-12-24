//! The layers in the far terrain (`docs/ROCK_LAYERS.md` §3 and §7, PR 5): what a
//! patch's faces show against the blocks themselves.

use super::Corners;
use crate::far::{self, Face, FaceDir, PatchHeights, PatchKey};
use crate::far_rock::WINDS_WHOLE;
use crate::maps_seed;
use crate::worldgen::canyon::calm::WHOLE;
use crate::worldgen::canyon::tests_walls::fixture_with_layers;
use crate::worldgen::canyon::Kind;
use crate::worldgen::map::maps::Maps;
use crate::worldgen::{places, WorldGen};

/// A patch of a world with layers, made as a worker makes it.
fn patch(gen: &WorldGen, key: PatchKey) -> PatchHeights {
    far::prepare(gen, key);
    far::generate(gen, key)
}

/// The quads a face is of, and for a wall those on its other side: a top's are its
/// own, a wall's the higher ones it hangs from.
fn quads(face: &Face) -> Vec<([i32; 2], Option<[i32; 2]>)> {
    let [i0, j0, i1, j1] = [face.i0, face.j0, face.i1, face.j1].map(i32::from);
    let across = |k: i32| match face.dir {
        FaceDir::PosX => ([i0 - 1, k], Some([i0, k])),
        FaceDir::NegX => ([i0, k], Some([i0 - 1, k])),
        FaceDir::PosZ => ([k, j0 - 1], Some([k, j0])),
        FaceDir::NegZ => ([k, j0], Some([k, j0 - 1])),
        FaceDir::Top => unreachable!(),
    };
    match face.dir {
        FaceDir::Top => (j0..j1)
            .flat_map(|j| (i0..i1).map(move |i| ([i, j], None)))
            .collect(),
        FaceDir::PosX | FaceDir::NegX => (j0..j1).map(across).collect(),
        FaceDir::PosZ | FaceDir::NegZ => (i0..i1).map(across).collect(),
    }
}

/// What [`check`] met: faces of rock that lies still, winds a little, and in full.
#[derive(Default, Debug)]
struct Met {
    still: usize,
    between: usize,
    whole: usize,
}

/// Holds every face of `patch` against the blocks: the rock of its quad's middle
/// column, on a wall that of the lower quad, block for block where the rock lies
/// still, and elsewhere at the one height in so many that the band is read at.
fn check(gen: &WorldGen, patch: &PatchHeights, faces: &[Face], met: &mut Met) {
    let maps = gen.maps();
    let layers = maps.rock_layers().expect("a world with layers");
    let q = patch.key.quad() as i32;
    let [ox, oz] = patch.key.origin().map(|v| v as i32);
    let step = (q / 4).max(8);
    for face in faces {
        let stone = u32::from(face.mix[0]) + u32::from(face.mix[1]) < 255;
        if face.water || !stone {
            assert_eq!((face.rock, face.winds), (0, 0), "{face:?}");
            continue;
        }
        let blocks = [face.top - face.rise.max(1) as i32, face.top - 1];
        for (own, beside) in quads(face) {
            let foot = |[i, j]: [i32; 2]| patch.stands(i, j).0;
            let lower = beside.filter(|&b| foot(b) < foot(own));
            let quad = lower.unwrap_or(own);
            let [x, z] = [ox + quad[0] * q + q / 2, oz + quad[1] * q + q / 2];
            let calms = maps.calms([x, z], [x, z]);
            let wind = calms.wind([x, foot(quad) - 1, z]);
            let folds = i64::from(wind.folds) * i64::from(WINDS_WHOLE);
            let share = ((folds * 2 + i64::from(WHOLE)) / (2 * i64::from(WHOLE))) as u8;
            let winds = match face.dir {
                FaceDir::Top if share > WINDS_WHOLE / 2 => WINDS_WHOLE,
                FaceDir::Top => 0,
                _ => share,
            };
            assert_eq!(face.winds, winds, "{face:?} at ({x}, {z})");
            let rows: Vec<i32> = if wind.is_calm() {
                (blocks[0]..=blocks[1]).collect()
            } else {
                let row = |y: i32| (y + step / 2).div_euclid(step);
                (row(blocks[0])..=row(blocks[1]))
                    .map(|k| k * step)
                    .collect()
            };
            for y in rows {
                let block = [x, y, z];
                let (bed, _) = Corners::over(layers, calms.clone(), block, block).bed_at(block);
                assert_eq!(face.rock, bed.rock + 1, "block {block:?} of {face:?}");
            }
            *match (wind.is_calm(), share) {
                (true, _) => &mut met.still,
                (false, WINDS_WHOLE) => &mut met.whole,
                (false, _) => &mut met.between,
            } += 1;
        }
    }
}

/// **A far patch wears the rock its blocks are of**: at a canyon, where the beds lie
/// straight, block for block; round it as they wind; far from every canyon too. At
/// the quads the voxels meet, and at the widest that is not one bed.
#[test]
fn a_far_patch_wears_its_beds() {
    let mut met = Met::default();
    for kind in [Kind::Narrow, Kind::Wide] {
        let f = fixture_with_layers(kind);
        let gen = f.gen();
        for [x, z] in f.wall_points(1) {
            // At the wall, and the way out of its reach.
            for (level, aside) in [(4, 0), (4, 400), (5, 900), (7, 0)] {
                let key = PatchKey::containing(level, i64::from(x + aside), i64::from(z));
                let patch = patch(&gen, key);
                check(&gen, &patch, &patch.faces, &mut met);
            }
        }
    }
    eprintln!("{met:?}");
    let gen = WorldGen::with_maps(1000, Maps::with_layers(maps_seed(1000)));
    let (x, z) = places::steep_place(&gen, 128, 40).expect("the seed has relief");
    for level in [0, 2, 3, 4, 5, 7] {
        let key = PatchKey::containing(level, i64::from(x), i64::from(z));
        let patch = patch(&gen, key);
        check(&gen, &patch, &patch.faces, &mut met);
    }
    eprintln!("{met:?}");
    assert!(
        met.still > 500 && met.between > 100 && met.whole > 500,
        "{met:?}"
    );
}

/// **No stone of the far terrain is plain in a world of layers**, also of a patch that
/// stands in, on its envelope whole or here and there: the quads that rise show rock
/// that nobody asked for while they lay.
#[test]
fn a_patch_that_stands_in_shows_no_plain_stone() {
    let gen = WorldGen::with_maps(1000, Maps::with_layers(maps_seed(1000)));
    let (x, z) = places::steep_place(&gen, 128, 40).expect("the seed has relief");
    let mut seen = 0;
    for level in [4, 6] {
        let key = PatchKey::containing(level, i64::from(x), i64::from(z));
        let mut patch = patch(&gen, key);
        patch.envelope = far::envelope_of(&gen, key);
        type Raised = fn(i32, i32) -> bool;
        let raised: [Raised; 3] = [|_, _| false, |_, _| true, |i, j| (i + j) % 2 == 0];
        for raised in raised {
            for face in patch.faces_standing_in(raised) {
                let stone = u32::from(face.mix[0]) + u32::from(face.mix[1]) < 255;
                assert_eq!(face.rock != 0, stone && !face.water, "{face:?}");
                seen += usize::from(stone);
            }
        }
    }
    assert!(seen > 3_000, "{seen} faces of stone");
}

/// **A far patch of layers makes nothing the list did not**: what the canyons near it
/// still is made by the worker that prepares it, for every width that reads their
/// walls, and the wider ones do not ask.
#[test]
fn a_far_patch_of_layers_is_prepared_whole() {
    let f = fixture_with_layers(Kind::Wide);
    let [x, z] = f.wall_points(1)[0];
    for level in [4, 6, 8, 9, 11] {
        // A world of its own, whose canyons nobody has read.
        let gen = WorldGen::with_maps(4000, Maps::with_layers(f.maps.seed()));
        let key = PatchKey::containing(level, i64::from(x), i64::from(z));
        far::prepare(&gen, key);
        let before = gen.maps().made_by_others();
        let patch = far::generate(&gen, key);
        assert_eq!(gen.maps().made_by_others(), before, "{key:?}");
        let beds = patch.beds.as_ref().expect("a world with layers");
        assert!(patch.tilts.is_empty());
        assert_ne!(
            *beds,
            crate::far_rock::Beds::none(),
            "{key:?} shows no rock"
        );
    }
}

/// **The layers cost a patch few faces more**: their walls are cut into bands, and the
/// wide quads, which are drawn where the colours are gone, are not.
#[test]
fn a_patch_of_layers_has_room_for_its_faces() {
    let seed = maps_seed(1000);
    let plain = WorldGen::with_maps(1000, Maps::for_the_game(seed));
    let layered = WorldGen::with_maps(1000, Maps::with_layers(seed));
    let (x, z) = places::steep_place(&plain, 128, 40).expect("the seed has relief");
    for level in [4, 5, 6, 7, 8, 10] {
        let key = PatchKey::containing(level, i64::from(x), i64::from(z));
        let [plain, layered] = [&plain, &layered].map(|gen| patch(gen, key));
        let beside_canyons = !plain.tilts.is_empty();
        let [plain, layered] = [plain, layered].map(|patch| patch.faces.len());
        let q = key.quad();
        eprintln!("quads of {q}: {plain} faces, with layers {layered}");
        assert!(layered <= far::PATCH_MAX_FACES / 2, "{key:?}: {layered}");
        if q >= 256 && !beside_canyons {
            assert_eq!(layered, plain, "{key:?}");
        }
    }
}
