//! **The trees of a wood as models** (`docs/BIOMES.md` §8.3): each crown as a few boxes
//! in the leaves' own texture, on its trunk.
//!
//! Beyond the ring where a tree stands in blocks a crown's hundreds of faces are a pixel
//! or two each, and a wood has thousands of trees in view. So a crown is drawn as the
//! boxes that take in most of it (`cubara_voxel::Crown::boxes_within`): as many as its
//! outline asks in the first ring of models, fewer further out, two on the far terrain.
//! Each face is as open to the sky and in as much daylight as the crown's own faces are
//! that way in the mean, so a crown keeps its shade where it changes form, and it wears
//! the same texture, so its colour. The tops are the exception, a step toward the next
//! form each time ([`TOPS_OPEN`]): in blocks a crown's top is a stair and shades itself,
//! and from 512 blocks on it is a square under the open sky.
//!
//! One model a form of crown ([`cubara_voxel::Crowns::forms`]): it stands on the tallest
//! trunk that form has, and a tree with a shorter one is drawn that much lower, its foot in
//! the ground ([`TreeShapes::sunk`](crate::TreeShapes::sunk)).

use crate::far_trees::{StandIn, StandInBox, StandInFace};
use crate::trees::{mark_upper, model_quads, tree_mesh, TreeModelMesh, TreeVertex};
use cubara_voxel::{
    leaf_light, sky_share, BlockId, BlockRegistry, Crown, CrownBox, Face, StructureRegistry,
    TreePart, UNDER_LEAVES,
};

/// How many boxes a crown is on the far terrain, where a few trees stand alone outside
/// the woods; the trunk is the third of a stand-in's boxes.
const FAR: usize = crate::far_trees::MAX_BOXES - 1;

/// How much of the way from the blocks' own shade to the open sky the tops of a model's
/// leaves go: where it takes the place of blocks, and further out. PROVISIONAL.
const TOPS_OPEN: [f32; 2] = [0.25, 0.5];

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
    /// Per direction, if the face is drawn, how open it is and the share of the daylight
    /// it stands in.
    faces: [Option<[f32; 2]>; 6],
    /// The direction's texture layer.
    layers: [u32; 6],
    leaves: bool,
}

/// The crown on its tallest trunk, as `boxes` and the trunk.
fn shown(
    registry: &BlockRegistry,
    [log, bough, leaves, ground]: [BlockId; 4],
    layer_of: &dyn Fn(&str) -> u32,
    crown: &Crown,
    boxes: Vec<CrownBox>,
    tops_open: f32,
) -> Vec<Shown> {
    let topmost = crown.trunk().1 - 1;
    let r = crown.reach();
    let bounds = ([-r, 0, -r], [r, topmost + crown.rows().1, r]);
    // The tree as it stands in blocks, for how open it is.
    let whole = tree_mesh(registry, layer_of, bounds, [log, leaves, ground], |p| {
        let wide = 0..crown.width();
        if wide.contains(&p[0]) && wide.contains(&p[2]) && p[1] <= topmost {
            return Some(TreePart::Trunk);
        }
        let leaf = crown.is_leaf(0, [p[0], p[1] - topmost, p[2]]);
        leaf.then_some(TreePart::Canopy)
    });
    let layers =
        |block| DIRECTIONS.map(|face| registry.texture_for_face(block, face).map_or(0, layer_of));
    let on_its_trunk = |[x, y, z]: [i32; 3]| [x, y + topmost, z];
    let boxes = boxes.into_iter().map(|b| CrownBox {
        lo: on_its_trunk(b.lo),
        hi: on_its_trunk(b.hi),
        ..b
    });
    let boxes: Vec<CrownBox> = boxes.collect();
    // The share of the daylight in a cell: the roof over it takes most of that, as in the
    // blocks near by, and less of it from the leaves.
    let share = |[x, y, z]: [i32; 3], on: BlockId| {
        let shade = if on == log {
            UNDER_LEAVES
        } else {
            leaf_light(UNDER_LEAVES)
        };
        match crown.is_roofed([x, y - topmost, z]) {
            true => f64::from(sky_share(shade)),
            false => 1.0,
        }
    };
    // The light of the tree's own faces that way, in the mean: how open they are, each
    // counted by the share of the daylight it stands in.
    let light = |d: usize, of: BlockId| {
        let layer = layers(of)[d];
        let mut sum = [0.0; 3];
        for q in model_quads(&whole).filter(|q| q.dir == d && q.layer == layer) {
            let (axis, u, v) = (d / 2, (d / 2 + 1) % 3, (d / 2 + 2) % 3);
            for (a, b) in (q.lo[0]..q.hi[0]).flat_map(|a| (q.lo[1]..q.hi[1]).map(move |b| (a, b))) {
                let mut front = [0; 3];
                front[axis] = if d.is_multiple_of(2) {
                    q.plane
                } else {
                    q.plane - 1
                };
                (front[u], front[v]) = (a, b);
                let day = share(front, of);
                sum = [sum[0] + q.open * day, sum[1] + day, sum[2] + 1.0];
            }
        }
        match sum {
            [_, _, 0.0] => [1.0; 2],
            [open, day, n] => [(open / day) as f32, (day / n) as f32],
        }
    };
    let show = |within: &CrownBox, of: BlockId| Shown {
        lo: within.lo,
        hi: within.hi,
        faces: std::array::from_fn(|d| {
            let lift = match DIRECTIONS[d] {
                Face::PosY if of == leaves => tops_open,
                _ => 0.0,
            };
            let lit = |[open, day]: [f32; 2]| [open + (1.0 - open) * lift, day];
            within.seen[d].then(|| lit(light(d, of)))
        }),
        layers: layers(of),
        leaves: of == leaves,
    };
    let mut out: Vec<Shown> = boxes.iter().map(|b| show(b, leaves)).collect();
    // The trunk's sides, up to where a box takes it in. Far away, where no boughs are drawn,
    // up into the highest box: no part of a crown floats over its trunk.
    let under = |y: &i32| !boxes.iter().any(|b| b.holds([0, *y, 0]));
    let far = tops_open == 0.0;
    let height = match boxes.iter().map(|b| b.lo[1]).max().filter(|_| far) {
        Some(highest) => highest + 1,
        None => (0..=topmost).take_while(under).count() as i32,
    };
    let trunk = CrownBox {
        lo: [0; 3],
        hi: [crown.width(), height, crown.width()],
        seen: [true, true, false, false, true, true],
    };
    out.push(show(&trunk, log));
    // Its boughs, where no leaves take them in: what holds a flat crown beside its trunk.
    let held =
        |b: &CrownBox| (0..3).any(|a| b.hi[a] <= b.lo[a]) || boxes.iter().any(|of| of.holds(b.lo));
    let near = tops_open > 0.0 && tops_open < TOPS_OPEN[1];
    for b in crown.bough_boxes().into_iter().filter(|_| near) {
        let b = CrownBox {
            lo: on_its_trunk(b.lo),
            hi: on_its_trunk(b.hi),
            ..b
        };
        if !held(&b) {
            out.push(show(&b, bough));
        }
    }
    out
}

/// The blocks each kind of tree is made of: its log, its boughs, its leaves and what it
/// stands on.
fn blocks_of(
    registry: &BlockRegistry,
    structures: &StructureRegistry,
) -> Option<Vec<[BlockId; 4]>> {
    let of = |tree: &cubara_voxel::StructureDef| {
        let log = &tree.trunk.block;
        let bough = tree.trunk.bough.as_ref().unwrap_or(log);
        let [log, bough, leaves, ground] = [log, bough, &tree.canopy.block, tree.grows_on.first()?]
            .map(|name| registry.id_of(name));
        Some([log?, bough?, leaves?, ground?])
    };
    structures.kinds().map(of).collect()
}

/// Every crown of the wood as a model of the fewest boxes whose outline is off by no more
/// than `hundredths` of its own ([`NEAR_BY`](cubara_voxel::NEAR_BY),
/// [`WIDE_BY`](cubara_voxel::WIDE_BY)), in the order of its file; none in a world without
/// woods.
pub fn models(
    registry: &BlockRegistry,
    structures: &StructureRegistry,
    layer_of: &dyn Fn(&str) -> u32,
    hundredths: u32,
) -> Vec<TreeModelMesh> {
    let (Some(crowns), Some(blocks)) = (structures.woods(), blocks_of(registry, structures)) else {
        return Vec::new();
    };
    let model = |crown: &Crown| {
        let mut out = TreeModelMesh::default();
        let boxes = crown.boxes_within(hundredths);
        let tops_open = TOPS_OPEN[usize::from(hundredths >= cubara_voxel::WIDE_BY)];
        for part in shown(
            registry,
            blocks[crown.kind()],
            layer_of,
            crown,
            boxes,
            tops_open,
        ) {
            for (d, light) in part.faces.iter().enumerate() {
                if let Some(light) = *light {
                    push_face(&mut out, &part, d, light);
                }
            }
        }
        mark_upper(&mut out);
        out
    };
    crowns.forms().map(model).collect()
}

/// The face `d` of the box, in its texture: a tile a block.
fn push_face(out: &mut TreeModelMesh, part: &Shown, d: usize, [open, day]: [f32; 2]) {
    let (axis, u, v) = (d / 2, (d / 2 + 1) % 3, (d / 2 + 2) % 3);
    let plane = if d.is_multiple_of(2) {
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
    if !d.is_multiple_of(2) {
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
        // Whether the texture is one of the leaves' greens, and the share of the daylight
        // (`trees.wgsl`'s `as_it_looks`).
        color: [f32::from(u8::from(part.leaves)), day, day],
        open,
        upper: 0.0,
    }));
    let quad = [0, 1, 2, 0, 2, 3].map(|k| first + k);
    out.indices.extend_from_slice(&quad);
}

/// Every far tree is drawn with the same faces (`far_trees.wgsl`), so a box keeps a side
/// of each axis also where another covers both of them.
fn as_drawn_far(mut boxes: Vec<CrownBox>) -> Vec<CrownBox> {
    for b in &mut boxes {
        for axis in 0..3 {
            if !b.seen[2 * axis] && !b.seen[2 * axis + 1] {
                b.seen[2 * axis] = true;
            }
        }
    }
    boxes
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
        boxes: shown(
            registry,
            blocks[crown.kind()],
            layer_of,
            crown,
            as_drawn_far(crown.boxes(FAR)),
            0.0,
        )
        .into_iter()
        .map(|part| StandInBox {
            min: part.lo.map(|v| v as f32),
            max: part.hi.map(|v| v as f32),
            faces: std::array::from_fn(|d| {
                part.faces[d].map(|[open, day]| StandInFace {
                    colour: colour_of(part.layers[d]).map(|c| c * day),
                    open,
                })
            }),
        })
        .collect(),
        tall: (crown.trunk().1 + crown.rows().1) as f32,
        seen: SEEN_AS,
    };
    crowns.forms().map(stand_in).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use cubara_voxel::{NEAR_BY, WIDE_BY};

    fn assets() -> (BlockRegistry, StructureRegistry) {
        let structures = crate::render::load_structures().in_a_wood();
        (crate::render::load_registry(), structures)
    }

    /// The models of a wood: one a form of crown, few enough faces, all of them outwards, and as
    /// tall and wide as the crown is.
    #[test]
    fn a_crown_is_a_few_boxes_on_its_trunk() {
        let (registry, structures) = assets();
        let crowns = structures.woods().expect("a wood").clone();
        let forms = crowns.forms().count();
        assert!(
            forms <= crate::far_trees::MAX_FORMS,
            "{forms} forms: the far trees' shader has no room for them all"
        );
        for hundredths in [NEAR_BY, WIDE_BY] {
            let models = models(&registry, &structures, &|_| 0, hundredths);
            assert_eq!(models.len(), crowns.forms().count());
            for (k, (model, crown)) in models.iter().zip(crowns.forms()).enumerate() {
                let boxes = crown.boxes_within(hundredths);
                let seen = boxes.iter().flat_map(|b| b.seen).filter(|&s| s).count();
                // (In the first ring its boughs too, six faces each at most.)
                let near = hundredths == NEAR_BY;
                let boughs = if near {
                    6 * crown.bough_boxes().len()
                } else {
                    0
                };
                let faces = model.indices.len() / 6;
                assert!(
                    (seen + 4..=seen + 4 + boughs).contains(&faces),
                    "crown {k}: {faces} faces for {seen}, {boughs} of its boughs"
                );
                for six in model.indices.chunks(6) {
                    let v = |i: usize| glam::Vec3::from(model.vertices[six[i] as usize].position);
                    let out = glam::Vec3::from(model.vertices[six[0] as usize].normal);
                    let turned = (v(1) - v(0)).cross(v(2) - v(0));
                    assert!(turned.dot(out) > 0.0, "crown {k}: a face looks inwards");
                }
                // From the trunk's foot to its boxes' top, and as wide as they are.
                for a in 0..3 {
                    let foot = if a == 1 { crown.trunk().1 - 1 } else { 0 };
                    let lo = boxes.iter().map(|b| b.lo[a] + foot).min().expect("a box");
                    let hi = boxes.iter().map(|b| b.hi[a] + foot).max().expect("a box");
                    let at = || model.vertices.iter().map(|v| v.position[a]);
                    let own = [at().fold(f32::MAX, f32::min), at().fold(f32::MIN, f32::max)];
                    let lo = if a == 1 { 0 } else { lo };
                    assert_eq!(own, [lo as f32, hi as f32], "crown {k} along {a}");
                }
            }
        }
    }

    /// Every far tree is drawn with the same indices, so every stand-in has a face on the
    /// same axes of the same boxes, whatever its crown.
    #[test]
    fn every_stand_in_draws_the_same_faces() {
        let (registry, structures) = assets();
        let all = stand_ins(&registry, &structures, &|_| 0, &|_| [0.5; 3]);
        assert!(all.len() > 10, "{} stand-ins", all.len());
        for (k, stand_in) in all.iter().enumerate() {
            assert_eq!(stand_in.slots(), all[0].slots(), "stand-in {k}");
        }
        assert_eq!(all[0].boxes.len(), crate::far_trees::MAX_BOXES);
    }

    /// The trunk of every stand-in ends inside its highest box, which stands over it: no
    /// crown floats.
    #[test]
    fn a_far_trunk_ends_inside_the_top_of_its_crown() {
        let (registry, structures) = assets();
        let all = stand_ins(&registry, &structures, &|_| 0, &|_| [0.5; 3]);
        for (k, stand_in) in all.iter().enumerate() {
            let (trunk, crown) = stand_in.boxes.split_last().expect("a trunk");
            let top = crown
                .iter()
                .max_by(|a, b| a.max[1].total_cmp(&b.max[1]))
                .expect("a crown");
            assert!(
                top.min[1] < trunk.max[1] && trunk.max[1] <= top.max[1],
                "stand-in {k}: the trunk ends at {}, its top box spans {} to {}",
                trunk.max[1],
                top.min[1],
                top.max[1]
            );
            for a in [0, 2] {
                assert!(
                    top.min[a] <= trunk.min[a] && trunk.max[a] <= top.max[a],
                    "stand-in {k}: the trunk is beside its top box"
                );
            }
        }
    }
}
