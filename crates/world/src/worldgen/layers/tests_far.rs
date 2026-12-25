//! The layers in the far terrain (`docs/ROCK_LAYERS.md` §3 and §7, PR 5): what a
//! patch's faces show against the blocks themselves.

use std::collections::BTreeMap;

use super::Corners;
use crate::far::{self, Face, FaceDir, PatchHeights, PatchKey};
use crate::far_rock::{Beds, MEAN_WHOLE};
use crate::maps_seed;
use crate::worldgen::canyon::tests_walls::fixture_with_layers;
use crate::worldgen::canyon::Kind;
use crate::worldgen::map::maps::Maps;
use crate::worldgen::map::LandRules;
use crate::worldgen::{places, WorldGen};
use cubara_voxel::rock::ROCKS;

/// A patch of a world with layers, made as a worker makes it.
fn patch(gen: &WorldGen, key: PatchKey) -> PatchHeights {
    far::prepare(gen, key);
    far::generate(gen, key)
}

/// The same where all its ground is bare rock. The steep slopes that are to show it have
/// soil on them for now (`docs/BIOMES.md` §7.2), so a mountain has too little of it for a
/// test to go by.
fn bare(gen: &WorldGen, key: PatchKey) -> PatchHeights {
    let mut patch = patch(gen, key);
    for ground in &mut patch.ground {
        ground.top = [0; 2];
        ground.sides = [[0; 2]; 4];
    }
    patch.beds = Beds::of(gen, key, &patch.tops, &patch.water, &patch.ground);
    patch.faces = patch.mesh_of(&patch.tops);
    patch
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

/// A colour with its parts squared, as light adds up.
type Light = [f64; 3];

fn own(rock: usize) -> Light {
    ROCKS[rock].srgb.map(|c| f64::from(c).powi(2))
}

/// The mean of all that is put in.
fn mean_of(all: impl Iterator<Item = Light>) -> Light {
    let (sum, n) = all.fold(([0.0; 3], 0.0), |(sum, n), light| {
        (std::array::from_fn(|c: usize| sum[c] + light[c]), n + 1.0)
    });
    sum.map(|v| v / n)
}

/// What a face of rock shows: so much of the mean of all rock, the rest its own.
fn shown(face: &Face) -> Light {
    let deck = (0..ROCKS.len()).flat_map(|k| std::iter::repeat_n(own(k), ROCKS[k].cards));
    let all = mean_of(deck);
    let own = own(usize::from(face.rock) - 1);
    let mean = f64::from(face.mean) / f64::from(MEAN_WHOLE);
    std::array::from_fn(|c| own[c] * (1.0 - mean) + all[c] * mean)
}

/// How far apart two colours are, in steps of 255 of the part that differs most.
fn steps(a: Light, b: Light) -> f64 {
    let apart = |c: usize| (a[c].sqrt() - b[c].sqrt()).abs();
    apart(0).max(apart(1)).max(apart(2))
}

/// What [`check`] met: how many faces of rock that lies still, and of the walls and the
/// tops of rock that winds, how far each is from the colour of the blocks behind it.
#[derive(Default)]
struct Met {
    still: usize,
    walls: Vec<f64>,
    tops: Vec<f64>,
}

impl Met {
    /// How many walls and tops, and how far they are off in the mean.
    fn off(&self) -> [(usize, f64); 2] {
        [&self.walls, &self.tops].map(|of| (of.len(), of.iter().sum::<f64>() / of.len() as f64))
    }
}

/// Holds every face of `patch` against the blocks. Where the rock lies still, block for
/// block, in the column at the middle of each of its quads; where it winds, by the mean
/// colour of what is there: the blocks behind a wall, those the ground shows under a top.
/// It looks at eight places along each quad.
fn check(gen: &WorldGen, patch: &PatchHeights, faces: &[Face], met: &mut Met) {
    let maps = gen.maps();
    let layers = maps.rock_layers().expect("a world with layers");
    let q = patch.key.quad() as i32;
    let [ox, oz] = patch.key.origin().map(|v| v as i32);
    let every = (q / 8).max(1) as usize;
    for face in faces {
        let stone = u32::from(face.mix[0]) + u32::from(face.mix[1]) < 255;
        if face.water || !stone {
            assert_eq!((face.rock, face.mean), (0, 0), "{face:?}");
            continue;
        }
        let blocks = face.top - face.rise.max(1) as i32..face.top;
        for (own_quad, beside) in quads(face) {
            let foot = |[i, j]: [i32; 2]| patch.stands(i, j).0;
            // The low corner of what it shows: of the quad, or of the wall's line.
            let line = beside.map_or(own_quad, |b| [0, 1].map(|a| own_quad[a].max(b[a])));
            let low = [ox + line[0] * q, oz + line[1] * q];
            // Along which axes it reaches a quad far.
            let wide = [0, 1].map(|a| beside.is_none_or(|b| b[a] == own_quad[a]));
            let middle = [0, 1].map(|a| low[a] + if wide[a] { q / 2 } else { 0 });
            let far = [0, 1].map(|a| low[a] + if wide[a] { q - 1 } else { 0 });
            let least = beside.map_or(foot(own_quad), |b| foot(b).min(foot(own_quad)));
            let calms = maps.calms(low, far);
            let calm = calms.wind([middle[0], least - 1, middle[1]]).is_calm();
            let mut seen: Vec<[i32; 3]> = Vec::new();
            if calm {
                seen.extend(blocks.clone().map(|y| [middle[0], y, middle[1]]));
            } else {
                for x in (low[0]..=far[0]).step_by(every) {
                    for z in (low[1]..=far[1]).step_by(every) {
                        match beside {
                            Some(_) => seen.extend(blocks.clone().map(|y| [x, y, z])),
                            None => seen.push([x, gen.surface_height(x, z), z]),
                        }
                    }
                }
            }
            let lowest = seen.iter().map(|at| at[1]).min().expect("a block");
            let highest = seen.iter().map(|at| at[1]).max().expect("a block");
            let [from, to] = [(low, lowest), (far, highest)].map(|([x, z], y)| [x, y, z]);
            let mut corners = Corners::over(layers, calms, from, to);
            let mut rock = |at: [i32; 3]| usize::from(corners.bed_at(at).0.rock);
            if calm {
                for at in seen {
                    let want = (rock(at) as u8 + 1, 0);
                    assert_eq!((face.rock, face.mean), want, "block {at:?} of {face:?}");
                }
                met.still += 1;
                continue;
            }
            let off = steps(shown(face), mean_of(seen.iter().map(|&at| own(rock(at)))));
            match face.dir {
                FaceDir::Top => met.tops.push(off),
                _ => met.walls.push(off),
            }
        }
    }
}

/// **A far patch wears the rock its blocks are of** at a canyon, where the beds lie
/// straight: block for block.
#[test]
fn a_far_patch_wears_a_canyons_beds() {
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
    eprintln!("{} faces of rock that lies still", met.still);
    assert!(met.still > 5_000, "{} of them", met.still);
}

/// **Where the beds wind a far patch wears the mean colour of those a face covers**, from
/// the quads the voxels meet to the widest. One bed of the several behind it would be
/// thirty to fifty steps off.
#[test]
fn a_far_patch_wears_the_mean_of_winding_beds() {
    let mut met = Met::default();
    let gen = WorldGen::with_maps(1000, Maps::with_layers(maps_seed(1000)));
    let (x, z) = places::steep_place(&gen, 128, 40).expect("the seed has relief");
    for level in [0, 2, 3, 4, 5, 7, 8] {
        let key = PatchKey::containing(level, i64::from(x), i64::from(z));
        let patch = bare(&gen, key);
        let mut own = Met::default();
        check(&gen, &patch, &patch.faces, &mut own);
        eprintln!("quads of {}: walls, tops {:.1?}", key.quad(), own.off());
        met.walls.append(&mut own.walls);
        met.tops.append(&mut own.tops);
    }
    let [(walls, wall), (tops, top)] = met.off();
    eprintln!("{walls} walls by {wall:.2}, {tops} tops by {top:.2}");
    // Measured: 20.2 and 19.9, of a colour read at four places a band; by width 12 to 27.
    // The land is one that no longer changes, so there is little room over it.
    assert!(walls > 10_000 && wall < 21.0, "{walls} walls, {wall} off");
    assert!(tops > 5_000 && top < 21.0, "{tops} tops, {top} off");
}

/// The colour of each square of `tile` blocks of the patch `whole`, all of it bare rock,
/// drawn with patches of `level`: its walls and tops, by their area.
fn squares(gen: &WorldGen, whole: PatchKey, level: u32, tile: i32) -> BTreeMap<[i32; 2], Light> {
    let mut sums: BTreeMap<[i32; 2], (Light, f64)> = BTreeMap::new();
    let n = 1 << (whole.level - level);
    for (i, j) in (0..n).flat_map(|j| (0..n).map(move |i| (i, j))) {
        let key = PatchKey::new(level, whole.x * n + i, whole.z * n + j);
        let q = key.quad() as i32;
        let origin = key.origin().map(|v| v as i32);
        for face in bare(gen, key).faces.iter().filter(|face| face.rock != 0) {
            let high = match face.dir {
                FaceDir::Top => q,
                _ => face.rise as i32,
            };
            let (light, area) = (shown(face), f64::from(q) * f64::from(high));
            for (quad, _) in quads(face) {
                let at = [0, 1].map(|a| (origin[a] + quad[a] * q).div_euclid(tile));
                let (sum, all) = sums.entry(at).or_default();
                *sum = std::array::from_fn(|c| sum[c] + area * light[c]);
                *all += area;
            }
        }
    }
    let mean = |(at, (sum, all)): ([i32; 2], (Light, f64))| (at, sum.map(|v| v / all));
    sums.into_iter().map(mean).collect()
}

/// **A slope keeps its colours when a far patch takes the place of the four finer ones
/// over it** (the owner's word on colours that shift between detail levels, #492): each
/// square as wide as one of its quads, and the slope as a whole, from the quads the
/// voxels meet to the widest.
#[test]
fn a_swap_changes_winding_rock_little() {
    let gen = WorldGen::with_maps(1000, Maps::with_layers(maps_seed(1000)));
    let (x, z) = places::steep_place(&gen, 128, 40).expect("the seed has relief");
    for (level, whole) in [(4, 6), (6, 8), (7, 8)] {
        let whole = PatchKey::containing(whole, i64::from(x), i64::from(z));
        let quad = 1 << level;
        let [fine, wide] = [level, level + 1].map(|level| squares(&gen, whole, level, 2 * quad));
        let both = fine.iter().filter_map(|(at, &a)| Some((a, *wide.get(at)?)));
        let both: Vec<(Light, Light)> = both.collect();
        let square = both.iter().map(|&(a, b)| steps(a, b)).sum::<f64>() / both.len() as f64;
        let [a, b] = [0, 1].map(|k| mean_of(both.iter().map(|&(a, b)| [a, b][k])));
        let slope = steps(a, b);
        eprintln!(
            "quads of {quad} for {}: {} squares change {square:.1} steps, the slope {slope:.1}",
            2 * quad,
            both.len()
        );
        assert!(both.len() > 500, "{} squares of rock", both.len());
        // Measured: 14.0 to 17.5, and 0.2 to 2.5, the most where the quads get so wide
        // that they show the mean of all rock.
        assert!(square < 18.5, "a square changes colour: {square} steps");
        assert!(slope < 3.0, "the slope changes colour: {slope} steps");
    }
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
        let mut patch = bare(&gen, key);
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
    let (seed, [x, z]) = (f.gen().seed(), f.wall_points(1)[0]);
    for level in [4, 6, 8, 9, 11] {
        // A world of its own, whose canyons nobody has read.
        let gen = WorldGen::with_maps(seed, Maps::with_layers(maps_seed(seed)));
        let key = PatchKey::containing(level, i64::from(x), i64::from(z));
        far::prepare(&gen, key);
        let before = gen.maps().made_by_others();
        let patch = far::generate(&gen, key);
        assert_eq!(gen.maps().made_by_others(), before, "{key:?}");
        let beds = patch.beds.as_ref().expect("a world with layers");
        assert!(patch.tilts.is_empty());
        // The two widest show no rock: no pit of a cave is drawn that far, and on
        // their plain ground no stone is bare.
        let shows = *beds != crate::far_rock::Beds::none();
        assert_eq!(shows, level <= 8, "{key:?}: beds {shows}");
    }
}

/// **The layers cost a patch few faces more**: its walls are cut into bands, those of the
/// widest quads, which show one colour, not at all. **There is room for them where all the
/// ground is bare**, as steep slopes are to be (`docs/BIOMES.md` §7.2).
#[test]
fn a_patch_of_layers_has_room_for_its_faces() {
    let seed = maps_seed(1000);
    // The land that `with_layers` has.
    let plain = Maps::game_on(seed, LandRules::AS_BUILT);
    let plain = WorldGen::with_maps(1000, plain);
    let layered = WorldGen::with_maps(1000, Maps::with_layers(seed));
    let (x, z) = places::steep_place(&plain, 128, 40).expect("the seed has relief");
    for level in [4, 5, 6, 7, 8, 10] {
        let key = PatchKey::containing(level, i64::from(x), i64::from(z));
        let laid_bare = bare(&layered, key).faces.len();
        let [plain, layered] = [&plain, &layered].map(|gen| patch(gen, key));
        let beside_canyons = !plain.tilts.is_empty();
        let [plain, layered] = [plain, layered].map(|patch| patch.faces.len());
        let q = key.quad();
        eprintln!("quads of {q}: {plain} faces, with layers {layered}, laid bare {laid_bare}");
        assert!(layered <= far::PATCH_MAX_FACES / 2, "{key:?}: {layered}");
        // One with more would show whole walls in one colour (`mesh_rock`).
        let room = far::PATCH_MAX_FACES * 3 / 4;
        assert!(laid_bare < room, "{key:?} laid bare: {laid_bare}");
        if q >= 256 && !beside_canyons {
            assert_eq!(layered, plain, "{key:?}");
        }
    }
}
