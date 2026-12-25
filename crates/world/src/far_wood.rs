//! The faces of a far patch where a wood stands on it (`docs/BIOMES.md` §8.3): a quad
//! that stands up wears its leaves, and at the wood's edge its trunks show under them.

use crate::far::{Face, FaceDir, PatchKey, PATCH_QUADS, TOPS_SIDE};
use crate::worldgen::wood::{Stand, SQUARE};
use cubara_voxel::rock::ROCKS;

/// The colour of a face of leaves, and of trunks, as [`Face::rock`] counts them: the
/// two after the rocks.
pub const LEAVES: u8 = ROCKS.len() as u8 + 1;
pub const TRUNKS: u8 = LEAVES + 1;

/// How open the sides of a crown and of the trunks under it are to the sky, in 255ths.
/// PROVISIONAL.
const CROWN_SIDE: u8 = 200;
const UNDER_THE_CROWN: u8 = 110;

/// `faces`, the mesh of the patch's `tops`, in the colours of what stands on it. A wall
/// at the edge of a wood is cut where the crowns end and where the ground begins; one
/// between two standing quads is a slope of crowns, leaves from top to foot.
///
/// Where quads are wider than two squares a tree is a pixel or two tall, and no wall is
/// cut: it is leaves, or the ground's where that is most of it.
pub(crate) fn clad(
    key: PatchKey,
    faces: Vec<Face>,
    tops: &[i32],
    stands: &[Option<(Stand, i32)>],
) -> Vec<Face> {
    let at = |[i, j]: [i32; 2]| (j + 1) as usize * TOPS_SIDE + (i + 1) as usize;
    let mut out = Vec::with_capacity(faces.len() + faces.len() / 4);
    for face in faces {
        let (i, j) = (face.i0 as i32, face.j0 as i32);
        let (own, beside) = match face.dir {
            FaceDir::Top => ([i, j], [i, j]),
            FaceDir::PosX => ([i - 1, j], [i, j]),
            FaceDir::NegX => ([i, j], [i - 1, j]),
            FaceDir::PosZ => ([i, j - 1], [i, j]),
            FaceDir::NegZ => ([i, j], [i, j - 1]),
        };
        let Some((stand, ground)) = stands[at(own)].filter(|_| !face.water) else {
            out.push(face);
            continue;
        };
        let of = |rock: u8, open: u8, face: Face| Face {
            mix: [0, 0],
            rock,
            open,
            mean: 0,
            trees: 0,
            ..face
        };
        if face.dir == FaceDir::Top {
            out.push(of(LEAVES, top_open(key, own, tops), face));
            continue;
        }
        let foot = face.top - face.rise as i32;
        if face.rise == 0 || stands[at(beside)].is_some() {
            out.push(of(LEAVES, CROWN_SIDE, face));
            continue;
        }
        if key.quad() > 2 * i64::from(SQUARE) {
            let of_ground = ground - foot > face.top - ground;
            out.push(if of_ground {
                face
            } else {
                of(LEAVES, CROWN_SIDE, face)
            });
            continue;
        }
        // From the top down: leaves, trunks, the ground it stands on.
        let crown = stand.from.max(foot);
        let trunks = ground.max(foot).min(crown);
        let ends = [(face.top, crown), (crown, trunks), (trunks, foot)];
        for (part, (hi, lo)) in ends.into_iter().enumerate() {
            let (hi, lo) = (hi.min(face.top), lo.min(face.top));
            if hi <= lo {
                continue;
            }
            let cut = Face {
                top: hi,
                rise: (hi - lo) as u32,
                border: face.border && lo == foot,
                ..face
            };
            out.push(match part {
                0 => of(LEAVES, CROWN_SIDE, cut),
                1 => of(TRUNKS, UNDER_THE_CROWN, cut),
                _ => cut,
            });
        }
    }
    out
}

/// How open the top of the standing quad is to the sky: by the corner rule of a voxel
/// cell, whose top it is up to quads of 8. A wider quad is many crowns, and each such
/// quad a little darker or lighter than the next, as they are.
fn top_open(key: PatchKey, [i, j]: [i32; 2], tops: &[i32]) -> u8 {
    let n = PATCH_QUADS as i32;
    let top = |i: i32, j: i32| {
        let [i, j] = [i, j].map(|v| v.clamp(-1, n));
        tops[(j + 1) as usize * TOPS_SIDE + (i + 1) as usize]
    };
    let own = top(i, j);
    let solid = |bx: i32, by: i32, bz: i32| by < top(bx, bz);
    let ao = cubara_voxel::face_ao_of(&solid, 1, 2, 0, own, j, i);
    let open = ao.iter().map(|&a| u32::from(a)).sum::<u32>() * 255 / 12;
    if key.quad() <= i64::from(SQUARE) {
        return open as u8;
    }
    let (x, z) = (key.x * n + i, key.z * n + j);
    let darker = crate::noise::hash(0x1EAF, x, key.level as i32, z) % 5 * 9;
    (open - open * darker as u32 / 255) as u8
}
