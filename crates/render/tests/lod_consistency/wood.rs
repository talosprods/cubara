//! **A tree of a wood ends as its next form** (`docs/BIOMES.md` §8.3): what the two sides
//! of a ring draw of it, where the dissolve shows some pixels of one and some of the
//! other. At 288 blocks the crown's boxes become fewer, at 512 they become a square of
//! the ground that stands up.

use cubara_render::crowns::models;
use cubara_voxel::{TreeLook, NEAR_BY, WIDE_BY};
use cubara_world::light::FactsCache;
use cubara_world::mesh::{mesh_node_lit, node_trees};
use cubara_world::node::NodeKey;
use cubara_world::wood::SQUARE;
use cubara_world::{TreeSite, WorldSnapshot};
use glam::Vec3;

use super::harness::{colour_delta, Setup};
use super::trees::{
    compare_trees, mesh_quads, model_tree, node_under, DrawnTree, TreeQuad, MIN_TREE_AREA,
};

/// The same two for each kind of tree by itself, in the order of a wood: oak, acacia,
/// birch, giant, jungle tree, spruce. The oak's are the bounds above. The others are a
/// little over what is measured, chosen, not derived: an acacia's flat plates lose the
/// most outline to fewer boxes, a birch's loose crown the most of its shade, and a spruce
/// is a fir to here and a cone beyond (measured 0.63: a fir beyond too would be 14 faces
/// more for every far spruce).
const OF_A_KIND: [(f64, f64); 6] = [
    (OUTLINE, 2.0),
    (0.43, 4.1),
    (OUTLINE, 4.7),
    (OUTLINE, 2.0),
    (OUTLINE, 3.5),
    (0.65, 2.0),
];

/// Trees with each form of crown.
const EACH: usize = 4;

/// How far a tree's outline may differ at 288 blocks in its worst view, as a share of it:
/// a little over what is measured, which is what the two sets of boxes may be off.
const OUTLINE: f64 = 0.25;
/// How far its colour may differ per direction at 288 and at 512 blocks (/255), a little
/// over what is measured (1.88 and 6.26). The boxes are as dim as the crown's own faces are
/// in the mean, their tops a step more open; a square stands in the open light.
const COLOUR: [f64; 2] = [2.0, 6.5];

/// `EACH` trees of a wood of oaks with every form of their crowns, around the origin.
fn sample(setup: &Setup) -> Vec<TreeSite> {
    let crowns = setup.structures.woods().expect("a wood");
    let blocks = setup.tree_blocks();
    let mut out: Vec<TreeSite> = Vec::new();
    for (cx, cz) in (0..64 * 64).map(|k| (k % 64 - 32, k / 64 - 32)) {
        let gen = &setup.gen;
        gen.trees_of_column(
            [cx, cz],
            blocks,
            |x, z| gen.is_wooded(x, z),
            |site| {
                let same = |t: &&TreeSite| crowns.form_of(t.look) == crowns.form_of(site.look);
                if out.iter().filter(same).count() < EACH {
                    out.push(site);
                }
            },
        );
    }
    out
}

/// `site` as the game draws it with the model whose outline is off `by` so much, its foot
/// at `foot`: turned, in its green and as far in the ground as its trunk is shorter than
/// the model's; with its `trunk` or without.
fn boxes(setup: &Setup, site: TreeSite, by: u32, foot: i32, trunk: bool) -> DrawnTree {
    let layer_of = |name: &str| setup.layer_of(name);
    let shapes = cubara_render::TreeShapes::of(&setup.structures);
    let mut models = models(&setup.registry, &setup.structures, &layer_of, by);
    let mut model = models.swap_remove(shapes.shape(site.height, site.look));
    if !trunk {
        // Its last four faces.
        model.indices.truncate(model.indices.len() - 4 * 6);
    }
    for v in &mut model.vertices {
        let turned = |[x, z]: [f32; 2]| (0..site.look.turn).fold([x, z], |[x, z], _| [-z, x]);
        let ([x, y, z], [nx, ny, nz]) = (v.position, v.normal);
        let [x, z] = turned([x - 0.5, z - 0.5]).map(|v| v + 0.5);
        v.position = [x, y, z];
        let [nx, nz] = turned([nx, nz]);
        v.normal = [nx, ny, nz];
        v.layer += v.color[0] * f32::from(site.look.shade);
    }
    let foot = foot - shapes.sunk(site.height, site.look);
    let at = Vec3::new(site.x as f32, foot as f32, site.z as f32);
    model_tree(setup, &model, at)
}

/// The faces of leaves of level 3's own mesh over the square `site` stands in.
fn square(setup: &Setup, snapshot: &WorldSnapshot, land: &FactsCache, site: TreeSite) -> DrawnTree {
    let green = match site.look.shade {
        0 => "oak_leaves".to_string(),
        k => format!("oak_leaves~{k}"),
    };
    let worn = setup.layer_of(&green);
    let layer_of = |name: &str| setup.layer_of(name);
    let lo = [site.x, site.z].map(|v| (v.div_euclid(SQUARE) * SQUARE) as f32);
    let hi = lo.map(|v| v + SQUARE as f32);
    let [nx, nz] = [site.x, site.z].map(|v| v.div_euclid(128));
    let mut quads = Vec::new();
    for ny in (site.base - 16).div_euclid(128)..=(site.base + 16).div_euclid(128) {
        let node = NodeKey::new(3, [nx, ny, nz]);
        let blocks = setup.tree_blocks();
        let Some(built) = mesh_node_lit(
            snapshot,
            &setup.registry,
            &layer_of,
            node,
            blocks,
            Some(land),
        ) else {
            continue;
        };
        let origin = Vec3::from(built.origin.map(|c| c as f32));
        for (layer, quad) in mesh_quads(setup, &built.mesh, origin) {
            // A wall is of the square behind it.
            let behind = quad.corners[0] - quad.normal() * 0.5;
            let of_the_square = |axis: usize, k: usize| {
                quad.normal()[axis] == 0.0 || (lo[k]..hi[k]).contains(&behind[axis])
            };
            let cut = TreeQuad {
                corners: quad
                    .corners
                    .map(|c| Vec3::new(c.x.clamp(lo[0], hi[0]), c.y, c.z.clamp(lo[1], hi[1]))),
                ..quad
            };
            if layer == worn && of_the_square(0, 0) && of_the_square(2, 1) && cut.area() > 0.0 {
                quads.push(cut);
            }
        }
    }
    DrawnTree { quads }
}

/// Per direction that both show enough of: how far their lit colours are apart, /255.
fn colours_apart(a: &DrawnTree, b: &DrawnTree) -> [f64; 6] {
    let ((area_a, lit_a), (area_b, lit_b)) = (a.faces(), b.faces());
    let mean = |lit: [f64; 3], area: f64| lit.map(|c| c / area);
    std::array::from_fn(|d| {
        if area_a[d].min(area_b[d]) < MIN_TREE_AREA {
            return 0.0;
        }
        colour_delta(mean(lit_a[d], area_a[d]), mean(lit_b[d], area_b[d]))
    })
}

/// **A tree ends as its next form**: at a ring both forms stand on the ground each side
/// draws under it, as high as the tree is and in its green, so that no pixel the dissolve
/// hands over shows a jump.
#[test]
fn a_tree_ends_as_its_next_form() {
    let setup = Setup::in_a_wood();
    let snapshot = setup.world.snapshot();
    let crowns = setup.structures.woods().expect("a wood").clone();
    let land = FactsCache::new(setup.tree_blocks(), &setup.registry);
    let trees = sample(&setup);
    assert_eq!(
        trees.len(),
        crowns.forms().filter(|form| form.kind() == 0).count() * EACH,
        "trees of each form"
    );
    let (mut worst, mut far) = ([0f64; 2], [0f64; 6]);
    for site in trees {
        let ground = |w: i32| {
            let [x, z] = [site.x, site.z].map(|v| v.div_euclid(w) * w);
            setup.gen.cell_top(x, z, w) + 1
        };
        // What the game stands there at the two levels, each on its own level's ground; and
        // the nearer one has gone up or down with it to the next one's by the time it is
        // handed over (#433).
        for (level, fewer) in [(1, false), (2, true)] {
            let node = node_under(&setup, level, site);
            let placed = node_trees(&snapshot, node, setup.tree_blocks(), None, None)
                .into_iter()
                .find(|t| (t.site.x, t.site.z) == (site.x, site.z))
                .unwrap_or_else(|| panic!("level {level} stands no tree at {site:?}"));
            assert_eq!(placed.boxes, fewer, "{site:?} at level {level}");
            assert_eq!(
                (placed.site.look, placed.site.height),
                (site.look, site.height)
            );
            assert_eq!(placed.site.base, ground(1 << level));
            if level == 1 {
                assert_eq!(placed.site.base + placed.morph, ground(4), "{site:?}");
            }
        }

        // 288 blocks.
        let near = boxes(&setup, site, NEAR_BY, ground(4), true);
        let wide = boxes(&setup, site, WIDE_BY, ground(4), true);
        let c = compare_trees(site, &near, &wide);
        assert_eq!(c.foot, 0.0, "{site:?} stands on another ground");
        assert!(c.top.abs() <= 1.0, "{site:?} is not its own height");
        for view in &c.views {
            worst[0] = worst[0].max(view.xor / view.area);
        }
        worst[1] = worst[1].max(c.worst_t3());

        // 512 blocks: the square is as high as the crown is in its mean, in its green.
        let square = square(&setup, &snapshot, &land, site);
        let crown = crowns.get(site.look);
        let mean_top = (site.base + site.height + crown.mean_top()) as f32;
        assert_eq!(square.top(), mean_top, "{site:?}: the square's top");
        let leaves = boxes(&setup, site, WIDE_BY, ground(4), false);
        let apart = colours_apart(&leaves, &square);
        far = std::array::from_fn(|d| far[d].max(apart[d]));
    }
    println!(
        "at 288: outline {:.3}, colour {:.2}/255; at 512, per direction: {far:.2?}/255",
        worst[0], worst[1]
    );
    assert!(worst[0] <= OUTLINE, "the outline at 288: {:.3}", worst[0]);
    assert!(worst[1] <= COLOUR[0], "the colour at 288: {:.2}", worst[1]);
    let far = far.into_iter().fold(0.0, f64::max);
    assert!(far <= COLOUR[1], "the colour at 512: {far:.2}");
}

/// **A tree of every kind ends as its next form** at 288 blocks, where its crown's boxes
/// become fewer: not the oak alone. Each crown by itself, on a ground of its own.
#[test]
fn a_tree_of_every_kind_has_the_next_forms_outline() {
    let setup = Setup::in_a_wood();
    let crowns = setup.structures.woods().expect("a wood").clone();
    let mut kinds = std::collections::BTreeSet::new();
    let mut over = Vec::new();
    let mut forms = std::collections::BTreeSet::new();
    for (n, crown) in crowns.all().iter().enumerate() {
        // The first crown of each form.
        if !forms.insert((crown.kind(), crown.trunk())) {
            continue;
        }
        let look = TreeLook {
            crown: n as u8,
            turn: 1,
            shade: 1,
        };
        let site = TreeSite {
            x: 0,
            z: 0,
            base: 64,
            height: crown.trunk().0,
            canopy_radius: crown.reach(),
            look,
        };
        let near = boxes(&setup, site, NEAR_BY, site.base, true);
        let wide = boxes(&setup, site, WIDE_BY, site.base, true);
        let c = compare_trees(site, &near, &wide);
        assert_eq!(c.foot, 0.0, "{site:?} stands on another ground");
        assert!(c.top.abs() <= 1.0, "{site:?} is not its own height");
        let outline = c.views.iter().map(|v| v.xor / v.area).fold(0.0, f64::max);
        println!(
            "kind {} trunk {:?}: outline {outline:.3}, colour {:.2}/255",
            crown.kind(),
            crown.trunk(),
            c.worst_t3()
        );
        let (most_outline, most_colour) = OF_A_KIND[crown.kind()];
        if outline > most_outline || c.worst_t3() > most_colour {
            over.push((crown.kind(), crown.trunk(), outline, c.worst_t3()));
        }
        kinds.insert(crown.kind());
    }
    assert_eq!(kinds.len(), 6, "every kind of a wood");
    assert!(
        over.is_empty(),
        "(kind, trunk, outline, colour) at 288: {over:?}"
    );
}

/// How far a tree's far form may be off the models of its last ring, per kind in the order
/// of a wood: the outline in its worst view, as a share of the models'. A little over what
/// is measured, chosen, not derived. **Higher than with the far boxes sought by what they
/// held** (0.17 to 0.40), which for many forms were the last ring's own two boxes and so off
/// by nothing: the far boxes are now sought by the crown's outline from the side, the last
/// ring's are not, but for the spruce's cone (the last one, back within what it was).
/// What holds them to the crown is `a_far_tree_has_the_shape_of_its_kind`.
const FAR_FORM: [f64; 6] = [0.67, 0.74, 0.67, 0.52, 0.63, 0.37];

/// **A tree's far form has the outline of its kind**: the step from the boxes of the last
/// ring to the two boxes on the far terrain, each crown by itself.
#[test]
fn a_tree_of_every_kind_ends_as_its_far_form() {
    let setup = Setup::in_a_wood();
    let crowns = setup.structures.woods().expect("a wood").clone();
    let layer_of = |name: &str| setup.layer_of(name);
    let stand_ins =
        cubara_render::far_trees::stand_ins(&setup.registry, &setup.structures, &layer_of);
    let mut worst = [(0f64, 0f64); 6];
    let mut near_worst = [0f64; 6];
    for (form, crown) in crowns.forms().enumerate() {
        let n = crowns.all().iter().position(|c| std::ptr::eq(c, crown));
        let site = TreeSite {
            x: 0,
            z: 0,
            base: 64,
            height: crown.trunk().1,
            canopy_radius: crown.reach(),
            look: TreeLook {
                crown: n.expect("its place") as u8,
                turn: 0,
                shade: 0,
            },
        };
        let wide = boxes(&setup, site, WIDE_BY, site.base, true);
        let near = boxes(&setup, site, NEAR_BY, site.base, true);
        let at = Vec3::new(0.0, 64.0, 0.0);
        let far = model_tree(&setup, &stand_ins[form].mesh(), at);
        let c = compare_trees(site, &wide, &far);
        assert_eq!(c.foot, 0.0, "{site:?} stands on another ground");
        let outline = c.views.iter().map(|v| v.xor / v.area).fold(0.0, f64::max);
        let from_near = compare_trees(site, &near, &far);
        let from_near = from_near
            .views
            .iter()
            .map(|v| v.xor / v.area)
            .fold(0.0, f64::max);
        let n = &mut near_worst[crown.kind()];
        *n = n.max(from_near);
        println!(
            "far form {form} kind {}: top {:.0}, outline {outline:.3}, colour {:.2}/255",
            crown.kind(),
            c.top,
            c.worst_t3()
        );
        let w = &mut worst[crown.kind()];
        *w = (w.0.max(outline), w.1.max(c.worst_t3()));
    }
    println!("far forms at worst, per kind: {worst:.3?}");
    println!("far forms off the near ring's: {near_worst:.3?}");
    for (kind, (outline, _)) in worst.into_iter().enumerate() {
        assert!(outline <= FAR_FORM[kind], "kind {kind}: {outline:.3}");
    }
}
