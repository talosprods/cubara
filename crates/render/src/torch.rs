//! The torch's model (`docs/LIGHT.md` §9.6): a stick, a wrap of charred cloth
//! and a flame, each a box or two. One model for wherever a torch is: on the
//! floor of the land or against a wall, in the hand, and lying about as an item.
//! It is drawn by the pipeline of what lies on the floor ([`crate::floor`]),
//! which is made for small things with a picture, placed one by one; a packed
//! vertex of the land knows whole blocks only.
//!
//! The flame stands still and shines at one strength: it does not flicker, and
//! nothing round it glows but what its light falls on.
//!
//! What is drawn is decided by pure functions, testable with no GPU: [`model`]
//! (the shape), [`standing`] and [`in_hand`] (where it is and which way it
//! points) and [`Torches`] (which of them are in sight).

use std::collections::BTreeMap;

use cubara_voxel::{torch, Aabb, Face, Torch, MAX_LIGHT};
use glam::{Mat3, Quat, Vec3};

use crate::anchor::{self, Anchor};
use crate::culling::Frustum;
use crate::floor::{FloorVertex, FACES, SHINES};
use crate::NodeId;

/// How bright the light a torch gives is in its own block, which its stick
/// stands in: `emits` in `assets/blocks/torch.ron`.
pub const LEVEL: u8 = 14;

/// The three pictures of a torch, in the order an instance names them
/// ([`crate::floor::FloorLook::Torch`]): its block's top, side and bottom.
#[derive(Clone, Copy)]
enum Picture {
    Flame = 0,
    Wood = 1,
    Wrap = 2,
}

/// One box of the model, in texels (sixteen to a block): `half` its width
/// either side of the middle, from height `low` to `high`.
struct Part {
    half: f32,
    low: f32,
    high: f32,
    picture: Picture,
    /// Which of its ends show: the top, the bottom. The others are inside.
    ends: [bool; 2],
}

/// From the foot up. PROVISIONAL.
const PARTS: [Part; 4] = [
    Part {
        half: 1.0,
        low: 0.0,
        high: 7.0,
        picture: Picture::Wood,
        ends: [false, true],
    },
    Part {
        half: 2.0,
        low: 7.0,
        high: 9.0,
        picture: Picture::Wrap,
        ends: [false, true],
    },
    Part {
        half: 2.0,
        low: 9.0,
        high: 11.0,
        picture: Picture::Flame,
        ends: [true, false],
    },
    Part {
        half: 1.0,
        low: 11.0,
        high: 13.0,
        picture: Picture::Flame,
        ends: [true, false],
    },
];

const TEXELS: f32 = 16.0;

/// The model, in blocks: upright, its foot at the origin. Each box shows the
/// part of its picture it would cover with that picture on its block, so a
/// texel of it is as large as one of the land.
pub fn model(out: &mut Vec<FloorVertex>) {
    for part in &PARTS {
        let shines = matches!(part.picture, Picture::Flame);
        let face = part.picture as u32 | if shines { SHINES } else { 0 };
        for (k, (n, right, down)) in FACES.into_iter().enumerate() {
            let upright = n[1] == 0.0;
            if !upright && !part.ends[k - 2] {
                continue;
            }
            // Half its size along `down`, and where its middle is.
            let tall = if upright {
                (part.high - part.low) / 2.0
            } else {
                part.half
            };
            let middle = match n[1] {
                1.0 => part.high,
                -1.0 => part.low,
                _ => (part.low + part.high) / 2.0,
            };
            // The window of the picture: round its middle, and for a side the
            // rows at the box's height.
            let row = if upright {
                TEXELS - middle
            } else {
                TEXELS / 2.0
            };
            let corner = |a: f32, b: f32| {
                let pos = std::array::from_fn(|i| {
                    let out = if upright { n[i] * part.half } else { 0.0 };
                    let up = if i == 1 { middle } else { 0.0 };
                    (up + out + right[i] * a * part.half + down[i] * b * tall) / TEXELS
                });
                let uv = [
                    (TEXELS / 2.0 + a * part.half) / TEXELS,
                    (row + b * tall) / TEXELS,
                ];
                (pos, uv)
            };
            let corners = [
                corner(-1.0, -1.0),
                corner(1.0, -1.0),
                corner(1.0, 1.0),
                corner(-1.0, 1.0),
            ];
            for i in [0, 3, 2, 0, 2, 1] {
                let (pos, uv) = corners[i];
                out.push(FloorVertex {
                    pos,
                    uv,
                    normal: n,
                    face,
                });
            }
        }
    }
}

/// Where a torch is and how it is turned: its foot, relative to the render
/// anchor, the turn of the upright [`model`], and its size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placed {
    pub foot: Vec3,
    pub turn: Quat,
    pub size: f32,
}

/// A torch on `on` of the block that holds it, whose own block's low corner is
/// `at`: upright on a floor, and leaning out from a wall.
pub fn standing(at: Vec3, on: Face) -> Placed {
    let out = Vec3::from_array(on.normal());
    Placed {
        foot: at + Vec3::from_array(torch::foot(on)),
        turn: match on {
            Face::PosY | Face::NegY => Quat::IDENTITY,
            // About the level line along the wall, so that up goes outward.
            _ => Quat::from_axis_angle(Vec3::Y.cross(out), torch::LEAN),
        },
        size: 1.0,
    }
}

/// Where the torch in the hand is before an eye at `eye` that looks along
/// `look`: low on the right, its flame leaning a little inward. PROVISIONAL.
///
/// All of it is nearer the eye than a wall can be, which is half a body's width
/// (`cubara_sim::physics::HALF_WIDTH`, 0.3), so it never goes into one, and
/// beyond the plane nearest the eye that is drawn at all.
pub fn in_hand(eye: Vec3, look: Vec3) -> Placed {
    // Right, up and back.
    const FOOT: Vec3 = Vec3::new(0.135, -0.135, -0.185);
    const SIZE: f32 = 0.105;
    const INWARD: f32 = 0.2;
    const AWAY: f32 = 0.25;
    let right = look.cross(Vec3::Y).normalize_or(Vec3::X);
    let view = Mat3::from_cols(right, right.cross(look), -look);
    Placed {
        foot: eye + view * FOOT,
        turn: Quat::from_mat3(&view) * Quat::from_rotation_z(INWARD) * Quat::from_rotation_x(-AWAY),
        size: SIZE,
    }
}

/// A torch in sight: where it stands, and the daylight there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct InSight {
    pub placed: Placed,
    pub sky: u8,
}

/// The torches of the nodes that are resident, by node: what the arena keeps
/// beside a node's faces ([`cubara_voxel::Mesh::torches`]).
#[derive(Default)]
pub(crate) struct Torches {
    nodes: BTreeMap<NodeId, ([i32; 3], Vec<Torch>)>,
    in_sight: Vec<InSight>,
}

impl Torches {
    /// The torches of node `id`, whose low corner is the block `origin`, from
    /// now on.
    pub fn set(&mut self, id: NodeId, origin: [i32; 3], torches: &[Torch]) {
        if torches.is_empty() {
            self.nodes.remove(&id);
        } else {
            self.nodes.insert(id, (origin, torches.to_vec()));
        }
    }

    pub fn remove(&mut self, id: NodeId) {
        self.nodes.remove(&id);
    }

    pub fn clear(&mut self) {
        self.nodes.clear();
    }

    /// Before a frame: which of them are in view of `frustum`, but for the ones
    /// in a node `veil` hides, which draws nothing. A frame without a torch
    /// anywhere has nothing to do here.
    pub fn look(&mut self, frustum: &Frustum, anchor: Anchor, veil: &crate::veil::Veil) {
        self.in_sight.clear();
        for (&id, (origin, torches)) in &self.nodes {
            if veil.hides(id) {
                continue;
            }
            for torch in torches {
                let block = std::array::from_fn(|k| origin[k] + i32::from(torch.at[k]));
                let at = anchor::offset(block, anchor);
                if frustum.intersects_aabb(&Aabb::new(at, at + Vec3::ONE)) {
                    self.in_sight.push(InSight {
                        placed: standing(at, torch.on),
                        sky: torch.sky.min(MAX_LIGHT),
                    });
                }
            }
        }
    }

    pub fn in_sight(&self) -> &[InSight] {
        &self.in_sight
    }

    /// The part of `block` that the torch in it fills, as the ray that aims at
    /// it has it ([`torch::aim_box`]); `None` where none stands.
    pub fn box_in(&self, block: [i32; 3]) -> Option<[[f32; 3]; 2]> {
        let mut all = self.nodes.values().flat_map(|(origin, torches)| {
            let place = |t: &Torch| std::array::from_fn(|k| origin[k] + i32::from(t.at[k]));
            torches.iter().map(move |t| (place(t), t.on))
        });
        let (_, on) = all.find(|&(at, _): &([i32; 3], _)| at == block)?;
        Some(torch::aim_box(on))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cubara_voxel::TORCH_FACES;

    fn vertices() -> Vec<FloorVertex> {
        let mut out = Vec::new();
        model(&mut out);
        out
    }

    fn at(placed: Placed, v: &FloorVertex) -> Vec3 {
        placed.foot + placed.turn * (Vec3::from_array(v.pos) * placed.size)
    }

    /// What one aims at is what one sees: on each of its five faces the model
    /// lies in the box the ray looks for (`cubara_voxel::torch::aim_box`), all
    /// but the little that goes into the wall, and nearly fills its height.
    #[test]
    fn the_model_fits_the_box_one_aims_at() {
        for (on, _) in TORCH_FACES {
            let [low, high] = torch::aim_box(on);
            let mut top = 0.0f32;
            for v in &vertices() {
                let p = at(standing(Vec3::ZERO, on), v).to_array();
                for k in 0..3 {
                    let into_the_wall = if k == 1 { 0.0 } else { 0.05 };
                    assert!(
                        p[k] >= low[k] - into_the_wall && p[k] <= high[k] + into_the_wall,
                        "{p:?} is out of {low:?} to {high:?}, on {on:?}"
                    );
                }
                top = top.max(p[1]);
            }
            assert!(top > high[1] - 0.05, "{top} under {high:?}, on {on:?}");
        }
    }

    /// Against a wall it leans away from that wall and touches it, and on the
    /// floor it stands upright in the middle of its block.
    #[test]
    fn it_leans_out_from_its_wall_and_its_foot_is_at_it() {
        for (on, _) in TORCH_FACES {
            let out = Vec3::from_array(on.normal());
            let ends = [0.0, 13.0 / 16.0].map(|y| {
                let v = FloorVertex {
                    pos: [0.0, y, 0.0],
                    uv: [0.0; 2],
                    normal: [0.0; 3],
                    face: 0,
                };
                at(standing(Vec3::ZERO, on), &v) - Vec3::splat(0.5)
            });
            let [foot, tip] = ends;
            if on == Face::PosY {
                assert_eq!([foot.x, foot.z, tip.x, tip.z], [0.0; 4]);
                assert_eq!(foot.y, -0.5);
                continue;
            }
            // The wall is half a block against `out` from the middle.
            assert!((foot.dot(out) + 0.5).abs() < 0.05, "{foot:?} on {on:?}");
            assert!(tip.dot(out) > foot.dot(out) + 0.2, "{tip:?} on {on:?}");
            assert!((tip - foot).cross(out).normalize().y.abs() < 1e-5);
        }
    }

    /// The frame round the torch one aims at is round that torch, wherever in the
    /// world its node lies, and gone with it.
    #[test]
    fn the_frame_is_round_the_torch_that_stands_there() {
        let one = |at, on| Torch { at, on, sky: 0 };
        let id = NodeId {
            level: 0,
            pos: [-1, 2, 0],
        };
        let mut all = Torches::default();
        let two = [one([3, 4, 5], Face::PosY), one([15, 0, 0], Face::NegX)];
        all.set(id, [-16, 32, 0], &two);
        let boxes = [Face::PosY, Face::NegX].map(|on| Some(torch::aim_box(on)));
        assert_ne!(boxes[0], boxes[1]);
        assert_eq!([[-13, 36, 5], [-1, 32, 0]].map(|b| all.box_in(b)), boxes);
        assert_eq!(all.box_in([3, 4, 5]), None, "in the node beside it");
        all.remove(id);
        assert_eq!(all.box_in([-1, 32, 0]), None, "its node is gone");
    }

    /// Every face of the model looks outward, or the pipeline would draw the far
    /// side of a box and not the near one.
    #[test]
    fn its_faces_look_outward() {
        for quad in vertices().as_chunks::<3>().0 {
            let [a, b, c] = [0, 1, 2].map(|i| Vec3::from_array(quad[i].pos));
            let n = (b - a).cross(c - a).normalize();
            assert!(n.dot(Vec3::from_array(quad[0].normal)) > 0.99, "{quad:?}");
        }
    }

    /// The hand's torch is out of reach of any wall and in front of the eye,
    /// whichever way the eye looks.
    #[test]
    fn the_one_in_the_hand_goes_into_no_wall() {
        for (yaw, pitch) in [(0.0, 0.0), (1.1, 0.7), (4.0, -1.5), (2.5, 1.5)] {
            let (sy, cy) = f32::sin_cos(yaw);
            let (sp, cp) = f32::sin_cos(pitch);
            let look = Vec3::new(cy * cp, sp, sy * cp);
            for v in &vertices() {
                let p = at(in_hand(Vec3::ZERO, look), v);
                let level = (p.x * p.x + p.z * p.z).sqrt();
                assert!(level < 0.3, "{level} from the eye, looking {look:?}");
                assert!(
                    p.dot(look) > crate::render::NEAR_PLANE,
                    "{p:?} is nearer than what is drawn, looking {look:?}"
                );
            }
        }
    }
}
