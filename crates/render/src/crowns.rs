//! **The trees of a wood as models** (`docs/BIOMES.md` §8.3): each crown as a few boxes
//! in the leaves' own texture, on its trunk.
//!
//! Beyond the ring where a tree stands in blocks a crown's hundreds of faces are a pixel
//! or two each, and a wood has thousands of trees in view. So a crown is drawn as the
//! boxes that take in most of it (`cubara_voxel::Crown::boxes`): [`NEAR`] of them in the
//! first ring of models, [`WIDE`] further out, two on the far terrain. Each face is as
//! open to the sky as the crown's own faces are that way inside its box, so a crown keeps
//! its shade where it changes form, and it wears the same texture, so its colour.
//!
//! One model a crown: it stands on the tallest trunk that crown has, and a tree with a
//! shorter one is drawn that much lower, its foot in the ground
//! ([`TreeShapes::sunk`](crate::TreeShapes::sunk)).

use crate::far_trees::{StandIn, StandInBox, StandInFace};
use crate::trees::{mark_upper, model_quads, tree_mesh, TreeModelMesh, TreeVertex};
use cubara_voxel::{BlockId, BlockRegistry, Crown, CrownBox, Face, StructureRegistry, TreePart};

/// How many boxes a crown is in the first ring of models, and further out.
pub const NEAR: usize = 5;
pub const WIDE: usize = 3;
/// ...and on the far terrain, where a few trees stand alone outside the woods; the
/// trunk is the third of a stand-in's boxes.
const FAR: usize = crate::far_trees::MAX_BOXES - 1;

/// How tall a tree of a wood counts as on the far terrain, in blocks, for where it fades
/// ([`StandIn::seen`]): the tallest lone oak's height, so that no tree is drawn, or its
/// patch made, further out than those are.
pub const SEEN_AS: f32 = 7.0;

const DIRECTIONS: [Face; 6] = [
    Face::PosX,
    Face::NegX,
    Face::PosY,
    Face::NegY,
    Face::PosZ,
    Face::NegZ,
];

/// A box of a tree model, its faces that can be seen: in blocks from the trunk's foot.
struct Shown {
    lo: [i32; 3],
    hi: [i32; 3],
    /// Per direction how open the face is, if it is drawn.
    faces: [Option<f32>; 6],
    /// The direction's texture layer.
    layers: [u32; 6],
    leaves: bool,
}

/// The crown on its tallest trunk, `n` boxes and the trunk.
fn shown(
    registry: &BlockRegistry,
    [log, leaves, ground]: [BlockId; 3],
    layer_of: &dyn Fn(&str) -> u32,
    crown: &Crown,
    n: usize,
) -> Vec<Shown> {
    let topmost = crown.trunk().1 - 1;
    let r = crown.reach();
    let bounds = ([-r, 0, -r], [r, topmost + crown.rows().1, r]);
    // The tree as it stands in blocks, for how open it is.
    let whole = tree_mesh(registry, layer_of, bounds, [log, leaves, ground], |p| {
        if p[0] == 0 && p[2] == 0 && p[1] <= topmost {
            return Some(TreePart::Trunk);
        }
        let leaf = crown.is_leaf(0, [p[0], p[1] - topmost, p[2]]);
        leaf.then_some(TreePart::Canopy)
    });
    let layers =
        |block| DIRECTIONS.map(|face| registry.texture_for_face(block, face).map_or(0, layer_of));
    let on_its_trunk = |[x, y, z]: [i32; 3]| [x, y + topmost, z];
    let boxes = crown.boxes(n).into_iter().map(|b| CrownBox {
        lo: on_its_trunk(b.lo),
        hi: on_its_trunk(b.hi),
        ..b
    });
    let boxes: Vec<CrownBox> = boxes.collect();
    // The mean openness of the tree's own faces that way inside the box, or anywhere.
    let open = |d: usize, layer: u32, within: &CrownBox| {
        let (mut near, mut all) = ([0.0; 2], [0.0; 2]);
        for q in model_quads(&whole).filter(|q| q.dir == d && q.layer == layer) {
            let (axis, u, v) = (d / 2, (d / 2 + 1) % 3, (d / 2 + 2) % 3);
            for (a, b) in (q.lo[0]..q.hi[0]).flat_map(|a| (q.lo[1]..q.hi[1]).map(move |b| (a, b))) {
                let mut cell = [0; 3];
                cell[axis] = q.plane - i32::from(d % 2 == 0);
                (cell[u], cell[v]) = (a, b);
                all = [all[0] + q.open, all[1] + 1.0];
                if within.holds(cell) {
                    near = [near[0] + q.open, near[1] + 1.0];
                }
            }
        }
        let [sum, count] = if near[1] > 0.0 { near } else { all };
        if count > 0.0 {
            (sum / count) as f32
        } else {
            1.0
        }
    };
    let show = |within: &CrownBox, layers: [u32; 6], leaves| Shown {
        lo: within.lo,
        hi: within.hi,
        faces: std::array::from_fn(|d| within.seen[d].then(|| open(d, layers[d], within))),
        layers,
        leaves,
    };
    let of_leaves = layers(leaves);
    let mut out: Vec<Shown> = boxes.iter().map(|b| show(b, of_leaves, true)).collect();
    // The trunk's sides, up to where a box takes it in.
    let under = |y: &i32| !boxes.iter().any(|b| b.holds([0, *y, 0]));
    let height = (0..=topmost).take_while(under).count() as i32;
    let trunk = CrownBox {
        lo: [0; 3],
        hi: [1, height, 1],
        seen: [true, true, false, false, true, true],
    };
    out.push(show(&trunk, layers(log), false));
    out
}

/// The blocks an oak is made of: its log, its leaves and what it stands on.
fn blocks_of(registry: &BlockRegistry, structures: &StructureRegistry) -> Option<[BlockId; 3]> {
    let oak = structures.get("cubara:oak")?;
    let [log, leaves, ground] =
        [&oak.trunk.block, &oak.canopy.block, &oak.grows_on].map(|name| registry.id_of(name));
    Some([log?, leaves?, ground?])
}

/// Every crown of the wood as a model of `n` boxes, in the order of its file; none in a
/// world without woods.
pub fn models(
    registry: &BlockRegistry,
    structures: &StructureRegistry,
    layer_of: &dyn Fn(&str) -> u32,
    n: usize,
) -> Vec<TreeModelMesh> {
    let (Some(crowns), Some(blocks)) = (structures.woods(), blocks_of(registry, structures)) else {
        return Vec::new();
    };
    let model = |crown: &Crown| {
        let mut out = TreeModelMesh::default();
        for part in shown(registry, blocks, layer_of, crown, n) {
            for (d, open) in part.faces.iter().enumerate() {
                if let Some(open) = *open {
                    push_face(&mut out, &part, d, open);
                }
            }
        }
        mark_upper(&mut out);
        out
    };
    crowns.all().iter().map(model).collect()
}

/// The face `d` of the box, in its texture: a tile a block.
fn push_face(out: &mut TreeModelMesh, part: &Shown, d: usize, open: f32) {
    let (axis, u, v) = (d / 2, (d / 2 + 1) % 3, (d / 2 + 2) % 3);
    let plane = if d % 2 == 0 {
        part.hi[axis]
    } else {
        part.lo[axis]
    };
    let corner = |a: i32, b: i32| {
        let mut p = [0.0f32; 3];
        (p[axis], p[u], p[v]) = (plane as f32, a as f32, b as f32);
        p
    };
    let (lo, hi) = (part.lo, part.hi);
    let mut corners = [
        corner(lo[u], lo[v]),
        corner(hi[u], lo[v]),
        corner(hi[u], hi[v]),
        corner(lo[u], hi[v]),
    ];
    // Counter-clockwise from outside: `u`, `v` and the axis turn one way round.
    if d % 2 == 1 {
        corners.reverse();
    }
    let first = out.vertices.len() as u32;
    out.vertices.extend(corners.map(|position| TreeVertex {
        position,
        normal: DIRECTIONS[d].normal(),
        // The bark runs upwards; leaves have no way up.
        uv: match axis {
            0 => [position[2], position[1]],
            1 => [position[0], position[2]],
            _ => [position[0], position[1]],
        },
        layer: part.layers[d] as f32,
        // Which of the leaves' shades is the instance's (`trees.wgsl`'s `WOODS`).
        color: [f32::from(u8::from(part.leaves)), 1.0, 1.0],
        open,
        upper: 0.0,
    }));
    let quad = [0, 1, 2, 0, 2, 3].map(|k| first + k);
    out.indices.extend_from_slice(&quad);
}

/// Every crown as a tree on the far terrain, in the flat colours of its textures.
pub fn stand_ins(
    registry: &BlockRegistry,
    structures: &StructureRegistry,
    layer_of: &dyn Fn(&str) -> u32,
    colour_of: &dyn Fn(u32) -> [f32; 3],
) -> Vec<StandIn> {
    let (Some(crowns), Some(blocks)) = (structures.woods(), blocks_of(registry, structures)) else {
        return Vec::new();
    };
    let stand_in = |crown: &Crown| StandIn {
        boxes: shown(registry, blocks, layer_of, crown, FAR)
            .into_iter()
            .map(|part| StandInBox {
                min: part.lo.map(|v| v as f32),
                max: part.hi.map(|v| v as f32),
                faces: std::array::from_fn(|d| {
                    let colour = colour_of(part.layers[d]);
                    part.faces[d].map(|open| StandInFace { colour, open })
                }),
            })
            .collect(),
        tall: (crown.trunk().1 + crown.rows().1) as f32,
        seen: SEEN_AS,
    };
    crowns.all().iter().map(stand_in).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assets() -> (BlockRegistry, StructureRegistry) {
        let structures = crate::render::load_structures().in_a_wood();
        (crate::render::load_registry(), structures)
    }

    /// The models of a wood: one a crown, few enough faces, all of them outwards, and as
    /// tall and wide as the crown is.
    #[test]
    fn a_crown_is_a_few_boxes_on_its_trunk() {
        let (registry, structures) = assets();
        let crowns = structures.woods().expect("a wood").clone();
        for (n, most) in [(NEAR, 32), (WIDE, 22)] {
            let models = models(&registry, &structures, &|_| 0, n);
            assert_eq!(models.len(), crowns.all().len());
            for (k, (model, crown)) in models.iter().zip(crowns.all()).enumerate() {
                let quads = model.indices.len() / 6;
                println!("crown {k} as {n} boxes: {quads} faces");
                assert!((8..=most).contains(&quads), "crown {k}: {quads} faces");
                for six in model.indices.chunks(6) {
                    let v = |i: usize| glam::Vec3::from(model.vertices[six[i] as usize].position);
                    let out = glam::Vec3::from(model.vertices[six[0] as usize].normal);
                    let turned = (v(1) - v(0)).cross(v(2) - v(0));
                    assert!(turned.dot(out) > 0.0, "crown {k}: a face looks inwards");
                }
                let top = model
                    .vertices
                    .iter()
                    .map(|v| v.position[1])
                    .fold(0.0, f32::max);
                let tall = crown.trunk().1 + crown.rows().1;
                assert!(
                    (tall as f32 - top).abs() <= 1.0,
                    "crown {k}: {top} of {tall}"
                );
                let wide = |v: &TreeVertex| v.position[0].max(v.position[2]) - 1.0;
                let wide = model.vertices.iter().map(wide).fold(0.0, f32::max);
                assert!(crown.reach() as f32 - wide <= 1.0, "crown {k}: {wide} wide");
            }
        }
    }
}
