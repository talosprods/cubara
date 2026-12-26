//! The shape of a torch (`docs/LIGHT.md` §9.6): where it stands in its block.
//! One place for what has to agree on it: the ray that aims at a torch
//! (`cubara_world::raycast`), the frame drawn round the one aimed at, and the
//! model drawn of it (`cubara_render::torch`).

use crate::mesh::Face;

/// One torch, as the mesh of the node it stands in lists it
/// ([`crate::Mesh::torches`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Torch {
    /// Its block, in the node's own coordinates.
    pub at: [u8; 3],
    /// The face of the block that holds it
    /// ([`BlockRegistry::torch_face`](crate::BlockRegistry::torch_face)).
    pub on: Face,
    /// The daylight in its block, 0 to 15.
    pub sky: u8,
}

/// How far a torch against a wall leans out from it, in radians.
pub const LEAN: f32 = 0.4;

/// Where the middle of its foot is, in its block. Against a wall it goes a
/// little way in, so nothing shows between the two.
pub fn foot(on: Face) -> [f32; 3] {
    let out = on.normal();
    match on {
        Face::PosY | Face::NegY => [0.5, 0.0, 0.5],
        _ => [0.5 - out[0] * 0.48, 0.2, 0.5 - out[2] * 0.48],
    }
}

/// The part of its block a torch fills, from corner to corner: what one aims
/// at, so that in a narrow passage one digs past a torch and not through it.
/// Written out and not worked out of [`LEAN`]: the ray that reads it is the
/// simulation's, and a sine is not the same number on every machine.
/// `the_model_fits_the_box_one_aims_at` (`cubara_render::torch`) holds the
/// model to it.
pub fn aim_box(on: Face) -> [[f32; 3]; 2] {
    const HALF: f32 = 0.15;
    const REACH: f32 = 0.5;
    let (low, high) = (0.15, 1.0);
    let beside = [0.5 - HALF, 0.5 + HALF];
    let [x, y, z] = match on {
        Face::PosY | Face::NegY => [beside, [0.0, 0.85], beside],
        Face::PosX => [[0.0, REACH], [low, high], beside],
        Face::NegX => [[1.0 - REACH, 1.0], [low, high], beside],
        Face::PosZ => [beside, [low, high], [0.0, REACH]],
        Face::NegZ => [beside, [low, high], [1.0 - REACH, 1.0]],
    };
    [[x[0], y[0], z[0]], [x[1], y[1], z[1]]]
}
