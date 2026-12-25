//! **A tree of a wood ends as its next form** (`docs/BIOMES.md` §8.3): what the two sides
//! of a ring draw of it, where the dissolve shows some pixels of one and some of the
//! other. At 288 blocks the model becomes three boxes, at 512 the boxes a square of the
//! ground that stands up.

use cubara_world::mesh::{mesh_node, node_trees};
use cubara_world::node::NodeKey;
use cubara_world::wood::SQUARE;
use cubara_world::{TreeSite, WorldSnapshot};
use glam::Vec3;

use super::harness::{colour_delta, Setup};
use super::trees::{
    compare_trees, draw, far_stand_in, mesh_quads, model_tree, node_under, DrawnTree, Rep,
    TreeQuad, MIN_TREE_AREA,
};

/// Trees of each trunk height.
const EACH: usize = 4;

/// NOT MEASURED YET, set by the first run and a little over it: how far a tree's outline
/// may differ at 288 blocks in its worst view (square blocks), and its colour per
/// direction at either ring (/255).
const OUTLINE: f64 = 6.0;
const COLOUR: f64 = 4.0;

/// `EACH` trees of a wood of every height, around the origin.
fn sample(setup: &Setup) -> Vec<TreeSite> {
    let blocks = setup.tree_blocks();
    let mut out: Vec<TreeSite> = Vec::new();
    for (cx, cz) in (0..64 * 64).map(|k| (k % 64 - 32, k / 64 - 32)) {
        let gen = &setup.gen;
        gen.trees_of_column(
            [cx, cz],
            blocks,
            |x, z| gen.is_wooded(x, z),
            |site| {
                if out.iter().filter(|t| t.height == site.height).count() < EACH {
                    out.push(site);
                }
            },
        );
    }
    out
}

/// The faces of leaves and trunks of level 3's own mesh over the square `site` stands in.
fn square(setup: &Setup, snapshot: &WorldSnapshot, site: TreeSite) -> DrawnTree {
    let worn = ["oak_leaves", "oak_log_side"].map(|n| setup.layer_of(n));
    let layer_of = |name: &str| setup.layer_of(name);
    let lo = [site.x, site.z].map(|v| (v.div_euclid(SQUARE) * SQUARE) as f32);
    let hi = lo.map(|v| v + SQUARE as f32);
    let [nx, nz] = [site.x, site.z].map(|v| v.div_euclid(128));
    let mut quads = Vec::new();
    for ny in (site.base - 16).div_euclid(128)..=(site.base + 16).div_euclid(128) {
        let node = NodeKey::new(3, [nx, ny, nz]);
        let blocks = setup.tree_blocks();
        let Some(built) = mesh_node(snapshot, &setup.registry, &layer_of, node, blocks) else {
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
            if worn.contains(&layer)
                && of_the_square(0, 0)
                && of_the_square(2, 1)
                && cut.area() > 0.0
            {
                quads.push(cut);
            }
        }
    }
    DrawnTree { quads }
}

/// Per direction that both show enough of: how far their lit colours are apart, /255.
fn colours_apart(a: &DrawnTree, b: &DrawnTree) -> f64 {
    let ((area_a, lit_a), (area_b, lit_b)) = (a.faces(), b.faces());
    (0..6)
        .filter(|&d| area_a[d].min(area_b[d]) >= MIN_TREE_AREA)
        .map(|d| {
            let mean = |lit: [f64; 3], area: f64| lit.map(|c| c / area);
            colour_delta(mean(lit_a[d], area_a[d]), mean(lit_b[d], area_b[d]))
        })
        .fold(0.0, f64::max)
}

/// **A tree ends as its next form**: at a ring both forms have the tree's own top, on the
/// ground each side draws under it, and its colours, so that no pixel the dissolve hands
/// over shows a jump.
#[test]
fn a_tree_ends_as_its_next_form() {
    let setup = Setup::in_a_wood();
    let snapshot = setup.world.snapshot();
    let trees = sample(&setup);
    assert_eq!(trees.len(), 3 * EACH, "trees of every height");
    let mut worst = [0f64; 3];
    for site in trees {
        let ground = |w: i32| {
            let [x, z] = [site.x, site.z].map(|v| v.div_euclid(w) * w);
            setup.gen.cell_top(x, z, w) + 1
        };
        // What the game stands there at level 2: boxes, on that level's ground.
        let node = node_under(&setup, 2, site);
        let placed = node_trees(&snapshot, node, setup.tree_blocks(), None, None)
            .into_iter()
            .find(|t| (t.site.x, t.site.z) == (site.x, site.z))
            .expect("level 2 stands the tree");
        assert!(placed.boxes, "{site:?} is no boxes at level 2");
        assert_eq!(placed.site.base, ground(4));
        let at = Vec3::new(site.x as f32, ground(4) as f32, site.z as f32);
        let boxes = model_tree(&setup, &far_stand_in(&setup, site), at);

        // 288 blocks.
        let near = Rep::Instance {
            level: 1,
            morphed: false,
        };
        let model = draw(&setup, &snapshot, site, near);
        let c = compare_trees(site, &model, &boxes);
        let step = (ground(4) - ground(2)) as f32;
        assert_eq!([c.top, c.foot], [step; 2], "{site:?} is not its own height");
        worst[0] = worst[0].max(c.worst_view_xor());
        worst[1] = worst[1].max(c.worst_t3());

        // 512 blocks: the square reaches to the tree's own top.
        let square = square(&setup, &snapshot, site);
        let step = (site.base - ground(4)) as f32;
        assert_eq!(
            square.top() - boxes.top(),
            step,
            "{site:?}: the square's top"
        );
        worst[2] = worst[2].max(colours_apart(&boxes, &square));
    }
    println!(
        "at 288: outline {:.2} square blocks, colour {:.2}/255; at 512: colour {:.2}/255",
        worst[0], worst[1], worst[2]
    );
    assert!(worst[0] <= OUTLINE, "the outline at 288: {:.2}", worst[0]);
    assert!(worst[1] <= COLOUR, "the colour at 288: {:.2}", worst[1]);
    assert!(worst[2] <= COLOUR, "the colour at 512: {:.2}", worst[2]);
}
