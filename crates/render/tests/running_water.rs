//! Water that runs, on screen (`docs/WATER_FLOW.md` section 7.3): which way
//! and how fast it goes, that it never jumps, and what a fall and foam are
//! drawn as. Each is asked of a frame of the window's own renderer; the
//! pictures themselves are pinned in `golden.rs`.

#[path = "common/gpu_lifecycle.rs"]
mod gpu_lifecycle;
#[path = "common/pool.rs"]
mod pool;
use pool::{sea_frame, sea_node, sea_quad, whole, NO_JOIN};

use cubara_render::{
    CameraPose, Lighting, MeshedNode, MorphParams, NodeId, Renderer, WaterMesh, WaterView,
};
use cubara_voxel::water::{
    WaterLook, CLOCK_SECONDS, FALLING, FLOW, MAX_FOAM, MAX_RUN, MAX_THIN, SPREADING, STILL,
};
use cubara_voxel::{Face, Mesh, Sheet, Vertex};
use glam::{DVec3, Vec3};

const W: u32 = 160;
const H: u32 = 120;
/// How wide a sheet is, past everything an eye over its middle sees. As wide
/// as one node's water can be: a vertex holds a place up to 255
/// (`cubara_voxel::Vertex`), and water is in blocks from its node's corner
/// whatever the node's scale.
const SHEET: i32 = 250;

fn renderer(test: &str) -> Option<Renderer> {
    let camera = CameraPose {
        eye: DVec3::ZERO,
        look_dir: Vec3::X,
    };
    let made = Renderer::offscreen(W, H, camera, cubara_render::ArenaCapacity::FLOOR);
    if made.is_none() {
        cubara_render::headless::skip_or_require_gpu(test);
    }
    made.map(|(renderer, _)| renderer)
}

fn node(pos: i32) -> NodeId {
    NodeId {
        level: 0,
        pos: [pos, 0, 0],
    }
}

/// A sheet of water round `middle`, a top face or a wall toward +z, wound as
/// the mesher winds a face, of vertices that are `water` of ones that stand.
fn sheet(face: Face, middle: [i32; 3], water: impl Fn(Vertex) -> Vertex) -> MeshedNode {
    let far = SHEET as u32;
    let half = SHEET / 2;
    let corners = [[0, 0], [far, 0], [far, far], [0, far]];
    let (vertices, origin): (Vec<[u32; 3]>, _) = match face {
        Face::PosY => (
            corners.map(|[z, x]| [x, 0, z]).into(),
            [middle[0] - half, middle[1], middle[2] - half],
        ),
        Face::PosZ => (
            corners.map(|[x, y]| [x, y, 0]).into(),
            [middle[0] - half, middle[1] - half, middle[2]],
        ),
        other => panic!("no sheet faces {other:?}"),
    };
    let vertices = vertices
        .into_iter()
        .map(|[x, y, z]| water(Vertex::new(x, y, z, 3, face, 0)));
    let mesh = Mesh {
        vertices: vertices.collect(),
        indices: vec![0, 1, 2, 0, 2, 3],
        ..Default::default()
    };
    let coarser = Vec::new();
    sea_node(node(0), origin, WaterMesh { mesh, coarser })
}

/// A wall of `layer` toward +z, [`SHEET`] cells of `cell` blocks wide and
/// high round `middle`, `out` cells in front of the plane through it.
fn rock(layer: u32, middle: [i32; 3], cell: f32, out: u32) -> MeshedNode {
    let reach = (SHEET as f32 * cell / 2.0) as i32;
    let far = SHEET as u32;
    let mut mesh = Mesh {
        vertices: [[0, 0], [far, 0], [far, far], [0, far]]
            .map(|[x, y]| Vertex::new(x, y, out, 3, Face::PosZ, layer))
            .into(),
        indices: vec![0, 1, 2, 0, 2, 3],
        ..Default::default()
    };
    mesh.group_by_face();
    MeshedNode {
        id: node(1),
        origin: [middle[0] - reach, middle[1] - reach, middle[2]],
        scale: cell,
        mesh,
        late_cover: Default::default(),
        local_aabb: cubara_render::Aabb::new(Vec3::ZERO, Vec3::splat(SHEET as f32 * cell.max(1.0))),
        trees: Vec::new(),
        tree_model: cubara_render::TreeModel::Oak,
        rise: 0.0,
        water: None,
    }
}

/// The frame of `nodes` alone.
fn frame(
    renderer: &mut Renderer,
    nodes: Vec<MeshedNode>,
    (eye, look_dir): (DVec3, Vec3),
    view: WaterView,
) -> Vec<u8> {
    renderer.clear_nodes();
    renderer.apply_node_updates([], nodes);
    renderer.set_water_view(view);
    sea_frame(renderer, CameraPose { eye, look_dir })
}

/// The share of pixels that are another colour in `b` than in `a`, past what
/// the rounding of a corner's place makes of one.
fn changed(a: &[u8], b: &[u8]) -> f64 {
    cubara_render::headless::compare(a, b, 8).differing_fraction
}

/// A lane whose water falls as fast as its speed says, and no faster or
/// slower.
const EVEN_LANE: u32 = 7;

/// Water that falls at `speed` in `lane`, of `sheet`.
fn falling(speed: u32, sheet: Sheet, lane: u32) -> impl Fn(Vertex) -> Vertex {
    move |v| {
        v.with_flow(FALLING, speed)
            .with_sheet(sheet)
            .with_lane(lane)
    }
}

/// The water of a top that runs `way` as much as a river can.
fn river(way: u32, speed: u32) -> impl Fn(Vertex) -> Vertex {
    move |v| v.with_flow(way, speed).with_run(MAX_RUN)
}

/// An eye close over a top round `middle`, and close in front of a wall.
fn over(middle: [i32; 3]) -> (DVec3, Vec3) {
    let at = DVec3::from(middle.map(f64::from));
    (at + DVec3::new(0.3, 3.0, 0.2), Vec3::new(0.3, -1.0, 0.2))
}

fn before(middle: [i32; 3]) -> (DVec3, Vec3) {
    let at = DVec3::from(middle.map(f64::from));
    (at + DVec3::new(0.3, 0.2, 3.0), Vec3::new(0.3, -0.2, -1.0))
}

/// Water that spreads `way` from a fall's foot, eight blocks of it round
/// `middle`, and at each corner as far from the foot as it is.
///
/// Not one distance for all of a [`sheet`]: that shows the same row of the
/// tile's texels everywhere, and each time the water has run a texel all of it
/// changes at once. At a whole block the row is told by the last bit of a sum,
/// and the frames of two clocks 1/2048 s apart were 10% of the pixels different
/// on an RTX 4060 -- 9% where the clock starts again, up to 21% at second 100.
fn pool(way: u32, middle: [i32; 3], foam: u32) -> MeshedNode {
    let (axis, back) = [(0, false), (1, false), (0, true), (1, true)][(way - SPREADING) as usize];
    let corners = [[0, 0], [0, 8], [8, 8], [8, 0]].map(|at: [i32; 2]| {
        let mut halves = [0; 2];
        halves[axis] = if back {
            2 * at[axis] - 17
        } else {
            2 * at[axis] + 1
        };
        halves[axis] = halves[axis].clamp(-15, 15);
        let [x, z] = at.map(|v| v as u32);
        river(way, 0)(Vertex::new(x, 0, z, 3, Face::PosY, 0))
            .with_foam(foam)
            .with_from_foot(halves)
    });
    let mesh = Mesh {
        vertices: corners.into(),
        indices: vec![0, 1, 2, 0, 2, 3],
        ..Default::default()
    };
    let origin = [middle[0] - 4, middle[1], middle[2] - 4];
    let coarser = Vec::new();
    sea_node(node(0), origin, WaterMesh { mesh, coarser })
}

/// Every kind of water that runs, with `foam`, and the eye that sees it.
fn every_running(foam: u32, middle: [i32; 3]) -> Vec<(String, MeshedNode, (DVec3, Vec3))> {
    let mut all = Vec::new();
    for way in 1..FALLING {
        let water = river(way, way % 4);
        let node = sheet(Face::PosY, middle, |v| water(v).with_foam(foam));
        all.push((format!("way {way}"), node, over(middle)));
    }
    for way in SPREADING..SPREADING + 4 {
        all.push((format!("way {way}"), pool(way, middle, foam), over(middle)));
    }
    let falls = [Sheet::Fall, Sheet::Strands, Sheet::Mist];
    for (lane, kind) in (0..16).zip(falls.into_iter().cycle()) {
        let water = falling(lane % 4, kind, lane);
        let node = sheet(Face::PosZ, middle, |v| water(v).with_foam(foam));
        all.push((format!("{kind:?}, lane {lane}"), node, before(middle)));
    }
    all
}

/// The water goes the way its face names at the speed it names: an eye that
/// drifts along with it sees it stand, and one that stays sees it move. Foam
/// goes with it and is not carried like a box on a belt: it changes on its
/// way.
#[test]
fn an_eye_that_drifts_with_the_water_sees_it_stand() {
    let _gpu = gpu_lifecycle::lock();
    let Some(mut renderer) = renderer("an_eye_that_drifts_with_the_water_sees_it_stand") else {
        return;
    };
    renderer.set_water_look(WaterLook {
        streaks: 1.0,
        ..WaterLook::GAME
    });
    // At no speed a whole number of blocks, which would look like none.
    let view = |clock| WaterView { clock, ..NO_JOIN };
    let clock = 0.4;
    for way in 1..=FALLING {
        let mut seen_from = |drift: DVec3, clock, foam| {
            let falls = falling(way % 4, Sheet::Fall, EVEN_LANE);
            let (node, (eye, look)) = if way == FALLING {
                let node = sheet(Face::PosZ, [0; 3], |v| falls(v).with_foam(foam));
                (node, before([0; 3]))
            } else {
                let water = river(way, way % 4);
                let node = sheet(Face::PosY, [0; 3], |v| water(v).with_foam(foam));
                (node, over([0; 3]))
            };
            frame(&mut renderer, vec![node], (eye + drift, look), view(clock))
        };
        let [x, z] = FLOW[way as usize].map(f64::from);
        let along = match way {
            FALLING => DVec3::NEG_Y,
            _ => DVec3::new(x, 0.0, z),
        };
        let run = along * f64::from(WaterLook::GAME.speeds[way as usize % 4]);
        let start = seen_from(DVec3::ZERO, 0.0, 0);
        let along = changed(&start, &seen_from(run * clock, clock, 0));
        let stayed = changed(&start, &seen_from(DVec3::ZERO, clock, 0));
        assert!(along < 0.02, "way {way}: {along} of the water moved");
        assert!(stayed > 0.2, "way {way}: only {stayed} of it moves at all");

        // Two seconds on, half of it foam.
        let start = seen_from(DVec3::ZERO, 0.0, MAX_FOAM / 2);
        let foam = changed(&start, &seen_from(run * 2.0, 2.0, MAX_FOAM / 2));
        assert!(foam > 0.1, "way {way}: only {foam} of the foam changes");
    }
}

/// `docs/WATER_FLOW.md` T33: the pattern lies in the world, so it stays where
/// it is when the anchor every place is measured from moves, whichever way
/// the water runs. And its clock starts again without a jump.
#[test]
fn the_water_does_not_jump_when_the_anchor_or_the_clock_does() {
    let _gpu = gpu_lifecycle::lock();
    let test = "the_water_does_not_jump_when_the_anchor_or_the_clock_does";
    let Some(mut renderer) = renderer(test) else {
        return;
    };
    // A place both the origin and the next line of the anchor's grid serve:
    // whichever the renderer comes from, it keeps.
    let middle = [2100, 0, 2100];
    let grid = f64::from(cubara_render::anchor::ANCHOR_GRID);
    let view = |clock| WaterView { clock, ..NO_JOIN };
    for (i, (name, ..)) in every_running(6, middle).iter().enumerate() {
        let mut come_from = |place: DVec3, clock| {
            let (_, sheet, eye) = every_running(6, middle).swap_remove(i);
            frame(&mut renderer, Vec::new(), (place, Vec3::X), view(clock));
            let frame = frame(&mut renderer, vec![sheet], eye, view(clock));
            (renderer.anchor(), frame)
        };
        let (origin, here) = come_from(DVec3::ZERO, 0.4);
        let (next, there) = come_from(DVec3::new(grid, 0.0, grid), 0.4);
        let line = grid as i32;
        assert_eq!((origin, next), ([0; 3], [line, 0, line]));
        let moved = changed(&here, &there);
        assert!(moved < 0.02, "{name}: {moved} of the water jumped");

        // A thirtieth of a texel's run from each other at the most.
        let (_, last) = come_from(DVec3::ZERO, CLOCK_SECONDS - 1.0 / 2048.0);
        let (_, first) = come_from(DVec3::ZERO, CLOCK_SECONDS);
        let moved = changed(&last, &first);
        assert!(moved < 0.05, "{name}: {moved} of the water started again");
    }
}

/// A sea or a lake is the same picture at every clock, to the byte, whatever
/// else its vertices carry.
#[test]
fn water_that_stands_does_not_move() {
    let _gpu = gpu_lifecycle::lock();
    let Some(mut renderer) = renderer("water_that_stands_does_not_move") else {
        return;
    };
    for foam in [0, MAX_FOAM] {
        let mut at = |clock| {
            let mut water = sea_quad(Vec::new());
            for v in &mut water.mesh.vertices {
                *v = v.with_flow(STILL, 3).with_foam(foam).with_run(foam);
            }
            let node = sea_node(node(0), [0; 3], water);
            let eye = (DVec3::new(8.0, 11.0, 8.0), Vec3::new(0.3, -1.0, 0.2));
            let view = WaterView { clock, ..NO_JOIN };
            frame(&mut renderer, vec![node], eye, view)
        };
        let start = at(0.0);
        for clock in [0.4, 100.3] {
            assert!(start == at(clock), "foam {foam}, clock {clock}");
        }
    }
}

/// The light of an sRGB byte, and a frame's mean of it.
fn light(byte: u8) -> f64 {
    let c = f64::from(byte) / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn mean_light(frame: &[u8]) -> [f64; 3] {
    let pixels = frame.as_chunks::<4>().0;
    [0, 1, 2].map(|c| pixels.iter().map(|p| light(p[c])).sum::<f64>() / pixels.len() as f64)
}

/// Water that runs as much as it can, a fall's and a river's, lets through the
/// share of light its look names, from rock just behind it and from rock far
/// behind alike. Water that runs no more than a lake goes by the way through
/// to the rock, as the lake does.
#[test]
fn a_fall_is_as_clear_whatever_stands_behind_it() {
    let _gpu = gpu_lifecycle::lock();
    let Some(mut renderer) = renderer("a_fall_is_as_clear_whatever_stands_behind_it") else {
        return;
    };
    let look = |fall_alpha| WaterLook {
        fall_alpha,
        // No thicker than the falls this asks about, or it would hide more.
        run_alpha: 0.0,
        streaks: 0.0,
        ..WaterLook::GAME
    };
    let mut look_at =
        |fall_alpha, behind: Option<i32>, water: Option<&dyn Fn(Vertex) -> Vertex>| {
            renderer.set_water_look(look(fall_alpha));
            let mut nodes = Vec::new();
            nodes.extend(behind.map(|blocks| rock(0, [0, 0, -blocks], 1.0, 0)));
            nodes.extend(water.map(|water| sheet(Face::PosZ, [0; 3], water)));
            mean_light(&frame(&mut renderer, nodes, before([0; 3]), NO_JOIN))
        };
    let falls = falling(3, Sheet::Fall, EVEN_LANE);
    let river = river(1, 3);
    for (name, water) in [
        ("a fall", &falls as &dyn Fn(Vertex) -> Vertex),
        ("a river", &river),
    ] {
        let whole = look_at(1.0, None, Some(water));
        for behind in [2, 40] {
            let bare = look_at(0.8, Some(behind), None);
            let seen = look_at(0.8, Some(behind), Some(water));
            for c in 0..3 {
                let expected = bare[c] * 0.2 + whole[c] * 0.8;
                assert!(
                    (seen[c] - expected).abs() < 0.01,
                    "{name}, rock {behind} behind, channel {c}: {} and not {expected}",
                    seen[c]
                );
            }
        }
    }
    let still = |v: Vertex| v.with_flow(STILL, 0);
    let barely = |v: Vertex| v.with_flow(1, 0).with_run(0);
    // How much less of the rock is seen over 40 blocks than over 2.
    let [lake, river] = [&still as &dyn Fn(Vertex) -> Vertex, &barely].map(|water| {
        let [near, far] = [2, 40].map(|behind| look_at(0.8, Some(behind), Some(water))[0]);
        near - far
    });
    assert!(
        lake > 0.02,
        "a wall of still water is as clear over 2 blocks as over 40 ({lake}): this could not \
         tell a fall's rule from the sea's"
    );
    assert!(
        (lake - river).abs() < 0.005,
        "a lake hides {lake} of the rock over the way, a river out of it {river}"
    );
}

/// Water is the darker the more it runs, from a lake's own colour, so that no
/// line shows where a lake becomes a river, to a fall's.
#[test]
fn water_is_the_darker_the_more_it_runs() {
    let _gpu = gpu_lifecycle::lock();
    let Some(mut renderer) = renderer("water_is_the_darker_the_more_it_runs") else {
        return;
    };
    // One node's surface, which has its tile's own coordinates.
    let mut colour = |water: &dyn Fn(Vertex) -> Vertex| {
        let mut sea = sea_quad(Vec::new());
        sea.mesh.vertices.iter_mut().for_each(|v| *v = water(*v));
        let node = sea_node(node(0), [0; 3], sea);
        let eye = (DVec3::new(8.3, 14.0, 8.2), Vec3::new(0.02, -1.0, 0.01));
        mean_light(&frame(&mut renderer, vec![node], eye, whole(1.0)))
    };
    let lake = colour(&|v| v);
    for (run, share) in [(0, 1.0), (MAX_RUN, f64::from(WaterLook::GAME.fall))] {
        let river = colour(&|v| v.with_flow(1, 0).with_run(run));
        for c in 0..3 {
            let is = river[c] / lake[c];
            assert!(
                (is - share).abs() < 0.03,
                "run {run}, channel {c}: {is}, not {share}"
            );
        }
    }
}

/// Water that runs is the clearer the thinner it is, down to a fifth of its
/// opacity: a sheet ends on open ground without a line.
#[test]
fn water_is_the_clearer_the_thinner_it_is() {
    let _gpu = gpu_lifecycle::lock();
    let Some(mut renderer) = renderer("water_is_the_clearer_the_thinner_it_is") else {
        return;
    };
    renderer.set_water_look(WaterLook {
        streaks: 0.0,
        ..WaterLook::GAME
    });
    let mut look_at = |stone: bool, thin: Option<u32>| {
        let mut nodes = Vec::new();
        nodes.extend(stone.then(|| rock(0, [0, 0, -2], 1.0, 0)));
        nodes.extend(thin.map(|thin| {
            let water = river(1, 1);
            sheet(Face::PosZ, [0; 3], |v| water(v).with_thin(thin))
        }));
        mean_light(&frame(&mut renderer, nodes, before([0; 3]), NO_JOIN))
    };
    let (bare, whole) = (look_at(true, None), look_at(false, Some(0)));
    for thin in [0, MAX_THIN / 2, MAX_THIN] {
        let seen = look_at(true, Some(thin));
        let hides = 1.0 - 0.8 * f64::from(thin) / f64::from(MAX_THIN);
        for c in 0..3 {
            let expected = bare[c] * (1.0 - hides) + whole[c] * hides;
            assert!(
                (seen[c] - expected).abs() < 0.01,
                "thin {thin}, channel {c}: {} and not {expected}",
                seen[c]
            );
        }
    }
}

/// Under a sheet that slants lie the tops and the sides of the steps, one
/// light and one dark: through water that runs they are not read, where
/// through a lake they are. A stream's ground shows by less than 13 parts in
/// a hundred of what it shows bare.
#[test]
fn the_ground_under_water_that_runs_is_not_read() {
    let _gpu = gpu_lifecycle::lock();
    let Some(mut renderer) = renderer("the_ground_under_water_that_runs_is_not_read") else {
        return;
    };
    renderer.set_water_look(WaterLook {
        streaks: 0.0,
        ..WaterLook::GAME
    });
    let mut look_at = |layer: u32, water: Option<&dyn Fn(Vertex) -> Vertex>| {
        let mut nodes = vec![rock(layer, [0, 0, -1], 1.0, 0)];
        nodes.extend(water.map(|water| sheet(Face::PosZ, [0; 3], water)));
        mean_light(&frame(&mut renderer, nodes, before([0; 3]), NO_JOIN))[1]
    };
    // The darkest and the lightest of the grounds there are.
    let mut grounds: Vec<(f64, u32)> = (0..8).map(|k| (look_at(k, None), k)).collect();
    grounds.sort_by(|a, b| a.0.total_cmp(&b.0));
    let [(dark, under), (light, over)] = [grounds[0], grounds[7]];
    assert!(light - dark > 0.05, "the grounds are alike: {grounds:?}");
    // How much two grounds differ through the water, of how much they differ
    // bare: what of them comes through.
    let mut read = |water: &dyn Fn(Vertex) -> Vertex| {
        let [a, b] = [over, under].map(|ground| look_at(ground, Some(water)));
        (a - b) / (light - dark)
    };
    let lake = read(&|v: Vertex| v.with_flow(STILL, 0));
    assert!(lake > 0.25, "this could not tell: a lake shows {lake}");
    // A brook on flat ground, and down steps of a block.
    for run in [2, 7] {
        let river = read(&|v: Vertex| v.with_flow(1, 1).with_run(run));
        println!("run {run}: the ground reads {river}, through a lake {lake}");
        assert!(river < 0.13, "run {run}: the ground reads {river}");
    }
}

/// A wall of a sheet that runs is lit nearly as its top is, so that a step it
/// hangs over shows no dark side. A lake's own wall is a block's side.
#[test]
fn a_sheets_wall_is_nearly_as_light_as_its_top() {
    let _gpu = gpu_lifecycle::lock();
    let Some(mut renderer) = renderer("a_sheets_wall_is_nearly_as_light_as_its_top") else {
        return;
    };
    renderer.set_water_look(WaterLook {
        streaks: 0.0,
        ..WaterLook::GAME
    });
    let mut beside_its_top = |run| {
        let faces = [(Face::PosZ, before([0; 3])), (Face::PosY, over([0; 3]))];
        let [wall, top] = faces.map(|(face, eye)| {
            let node = sheet(face, [0; 3], |v| v.with_flow(3, 1).with_run(run));
            mean_light(&frame(&mut renderer, vec![node], eye, whole(1.0)))[2]
        });
        wall / top
    };
    let (lake, runs) = (beside_its_top(0), beside_its_top(9));
    assert!(lake < 0.7, "a lake's wall has {lake} of its top's light");
    assert!(
        runs > 0.9,
        "a sheet's wall has only {runs} of its top's light"
    );
}

/// The streaks of a sheet run on over an edge: the last of its top and the
/// first of its wall are the same ones. And down the wall they go two blocks
/// in the time they go one over the ground.
#[test]
fn the_streaks_run_on_over_an_edge() {
    let _gpu = gpu_lifecycle::lock();
    let Some(mut renderer) = renderer("the_streaks_run_on_over_an_edge") else {
        return;
    };
    renderer.set_water_look(WaterLook {
        streaks: 1.0,
        ..WaterLook::GAME
    });
    let water = |v: Vertex| v.with_flow(3, 0).with_run(9);
    let at = |clock| WaterView {
        clock,
        ..whole(1.0)
    };
    // A top that ends where the wall under it begins, level with the middle of
    // the frame. Half a texel of the way on, or the edge would lie between two
    // of them.
    let top = sheet(Face::PosY, [0, 0, -SHEET / 2], water);
    let wall = MeshedNode {
        id: node(1),
        ..sheet(Face::PosZ, [0, -SHEET / 2, 0], water)
    };
    let eye = (DVec3::new(0.3, 1.5, 1.5), Vec3::new(0.0, -1.0, -1.0));
    let seen = frame(&mut renderer, vec![top, wall], eye, at(1.0 / 32.0));
    // The tones of a row of the frame, whatever light it is in.
    let tones = |y: u32| {
        let row = &seen.as_chunks::<4>().0[(y * W) as usize..][..W as usize];
        let lights: Vec<f64> = row.iter().map(|p| light(p[2])).collect();
        let mean = lights.iter().sum::<f64>() / f64::from(W);
        lights.into_iter().map(|l| l / mean).collect::<Vec<_>>()
    };
    let apart = |a: &[f64], b: &[f64]| {
        std::iter::zip(a, b)
            .map(|(a, b)| (a - b).abs())
            .sum::<f64>()
            / f64::from(W)
    };
    let (above, below) = (tones(H / 2 - 1), tones(H / 2));
    let mut elsewhere = below.clone();
    elsewhere.rotate_left(W as usize / 2);
    let [on, off] = [&below, &elsewhere].map(|row| apart(&above, row));
    assert!(off > 0.3, "streaks {off} apart: this could tell nothing");
    assert!(
        on < 0.15,
        "the streaks tear at the edge: {on} apart, of {off}"
    );

    let mut from = |lower: f64, clock| {
        let wall = sheet(Face::PosZ, [0; 3], water);
        let (eye, look) = before([0; 3]);
        let eye = (eye - DVec3::Y * lower, look);
        frame(&mut renderer, vec![wall], eye, at(clock))
    };
    let start = from(0.0, 0.0);
    let twice = changed(&start, &from(0.8, 0.4));
    let once = changed(&start, &from(0.4, 0.4));
    assert!(twice < 0.02, "{twice} of the wall moved another way");
    assert!(once > 0.2, "only {once} of the wall moves at all");
}

/// Where water turns, its streaks go over into those of the other way from the
/// one corner to the next. No row of the picture breaks off from the row over
/// it, and halfway between two ways there is as much on the water as where it
/// runs one. With a way for each face, every block's border showed.
#[test]
fn where_its_way_turns_no_streak_breaks_off() {
    let _gpu = gpu_lifecycle::lock();
    let Some(mut renderer) = renderer("where_its_way_turns_no_streak_breaks_off") else {
        return;
    };
    renderer.set_water_look(WaterLook {
        streaks: 1.0,
        ..WaterLook::GAME
    });
    // A wall of bands a block high. At every other height it runs straight
    // down, and aslant at those between.
    let mut mesh = Mesh::default();
    for band in 0..16 {
        let far = SHEET as u32;
        let start = mesh.vertices.len() as u32;
        for [x, y] in [[0, band], [far, band], [far, band + 1], [0, band + 1]] {
            let v = Vertex::new(x, y, 0, 3, Face::PosZ, 0);
            mesh.vertices.push(v.with_flow(3 - y % 2, 0).with_run(9));
        }
        mesh.indices.extend([0, 1, 2, 0, 2, 3].map(|i| start + i));
    }
    let coarser = Vec::new();
    let wall = sea_node(node(0), [-SHEET / 2, -8, 0], WaterMesh { mesh, coarser });
    let eye = (DVec3::new(0.3, 0.0, 6.0), -Vec3::Z);
    let seen = frame(&mut renderer, vec![wall], eye, whole(1.0));
    // How far each pixel of each row is from the row's mean.
    let rows: Vec<Vec<f64>> = seen
        .chunks(W as usize * 4)
        .map(|row| {
            let lights: Vec<f64> = row.as_chunks::<4>().0.iter().map(|p| light(p[2])).collect();
            let mean = lights.iter().sum::<f64>() / f64::from(W);
            lights.into_iter().map(|l| l / mean - 1.0).collect()
        })
        .collect();
    let mean = |all: Vec<f64>| all.iter().sum::<f64>() / all.len() as f64;
    let apart = |a: &[f64], b: &[f64]| mean(a.iter().zip(b).map(|(a, b)| (a - b).abs()).collect());
    let steps = rows.windows(2).map(|r| apart(&r[0], &r[1]));
    let worst = steps.fold(0.0, f64::max);
    let strangers = mean(rows.iter().map(|r| apart(&r[..80], &r[80..])).collect());
    assert!(
        strangers > 0.3,
        "{strangers} apart: this could tell nothing"
    );
    assert!(worst < 0.6 * strangers, "a break: {worst} of {strangers}");

    // The height of a row in blocks, and how far that is from the nearest
    // corner: 0 where it runs one way, a half where it is as much the other.
    let off_corner = |y: usize| {
        let up = (f64::from(H) / 2.0 - y as f64 - 0.5) * 6.0 * 2.0 * 30f64.to_radians().tan();
        let up = up / f64::from(H);
        (up - up.round()).abs()
    };
    let spread = |from: f64, to: f64| {
        let there = (0..H as usize).filter(|y| (from..to).contains(&off_corner(*y)));
        mean(
            there
                .flat_map(|y| rows[y].iter().map(|t| t.abs()))
                .collect(),
        )
    };
    let (straight, between) = (spread(0.0, 0.1), spread(0.4, 0.5));
    assert!(
        between > 0.8 * straight,
        "{between} in a turn, {straight} beside it"
    );
}

/// Water that runs shows from outside only. A fall seen from behind is seen
/// through the river it comes from, and a river's top from below through the
/// bend before it; drawn later, either would lie over the face one sees it
/// through. An eye in the water sees every face from inside; and water that
/// stands is seen from both, as it was.
#[test]
fn water_that_runs_is_drawn_from_its_outside_only() {
    let _gpu = gpu_lifecycle::lock();
    let Some(mut renderer) = renderer("water_that_runs_is_drawn_from_its_outside_only") else {
        return;
    };
    let before = before([0; 3]);
    let behind = (DVec3::new(0.3, 0.2, -3.0), Vec3::new(0.3, -0.2, 1.0));
    let above = over([0; 3]);
    let below = (DVec3::new(0.3, -3.0, 0.2), Vec3::new(0.3, 1.0, 0.2));
    let (wall, top) = (Face::PosZ, Face::PosY);
    for (face, way, eye, under_water, shows) in [
        (wall, FALLING, before, false, true),
        (wall, FALLING, behind, false, false),
        (wall, FALLING, behind, true, true),
        // A step in a river, toward it and along it.
        (wall, 3, behind, false, false),
        (wall, 1, behind, false, false),
        (wall, STILL, behind, false, true),
        (top, 1, above, false, true),
        (top, 1, below, false, false),
        (top, 1, below, true, true),
        (top, STILL, below, false, true),
    ] {
        let view = WaterView {
            under_water,
            ..NO_JOIN
        };
        let mut seen = |water: bool| {
            let water = water.then(|| sheet(face, [0; 3], |v| v.with_flow(way, 0).with_run(9)));
            frame(&mut renderer, water.into_iter().collect(), eye, view)
        };
        let drawn = changed(&seen(false), &seen(true));
        assert!(
            if shows { drawn > 0.5 } else { drawn == 0.0 },
            "{face:?}, way {way}, from {}, under water {under_water}: {drawn} of it is drawn",
            eye.0
        );
    }
}

/// Foam lies over as much of the water as there is of it, and as much from
/// afar as from close by, where one pixel sees many texels.
#[test]
fn there_is_as_much_foam_from_afar_as_from_near() {
    let _gpu = gpu_lifecycle::lock();
    let Some(mut renderer) = renderer("there_is_as_much_foam_from_afar_as_from_near") else {
        return;
    };
    let mut whitened = |height: f64, foam| {
        // Opaque, so the water's colour is all there is to see.
        let water = river(1, 0);
        let node = sheet(Face::PosY, [0; 3], |v| water(v).with_foam(foam));
        let eye = (DVec3::new(0.3, height, 0.2), Vec3::new(0.05, -1.0, 0.02));
        mean_light(&frame(&mut renderer, vec![node], eye, whole(1.0)))[0]
    };
    // What foam adds to the bare water, whatever haze lies between: from
    // where a texel is several pixels, a tenth of one, and a twentieth. From
    // higher up one sees past the sheet's sides.
    let heights = [8.0, 40.0, 140.0];
    let bare = heights.map(|height| whitened(height, 0));
    let mut less = [0.0; 3];
    for foam in 1..=MAX_FOAM {
        let mut adds = heights.map(|height| whitened(height, foam));
        std::iter::zip(&mut adds, bare).for_each(|(adds, bare)| *adds -= bare);
        assert!(
            std::iter::zip(adds, less).all(|(adds, less)| adds > less - 0.002),
            "foam {foam} is less white ({adds:?}) than less of it ({less:?})"
        );
        less = adds;
        let [near, middle, far] = adds;
        assert!(
            (near - middle).abs() < 0.045 && (near - far).abs() < 0.045,
            "foam {foam}: {near} from near, {middle}, {far} from afar"
        );
    }
    assert!(less[0] > 0.2, "the most foam whitens by {} only", less[0]);
}

/// Foam is no lamp: at night it has as little of the day's light left as the
/// water under it.
#[test]
fn foam_goes_dark_with_the_water_at_night() {
    let _gpu = gpu_lifecycle::lock();
    let Some(mut renderer) = renderer("foam_goes_dark_with_the_water_at_night") else {
        return;
    };
    let eye = (DVec3::new(0.3, 6.0, 0.2), Vec3::new(0.05, -1.0, 0.02));
    let mut lit = |hour, foam| {
        renderer.set_hour(hour);
        let water = river(1, 0);
        let node = sheet(Face::PosY, [0; 3], |v| water(v).with_foam(foam));
        mean_light(&frame(&mut renderer, vec![node], eye, whole(1.0)))[2]
    };
    // Midnight's, and six in the morning's: no colour is at its brightest.
    let [water, foam] = [0, MAX_FOAM].map(|foam| lit(0.0, foam) / lit(0.25, foam));
    assert!(
        water < 0.5,
        "the night's water has {water} of the day's light"
    );
    assert!(
        (foam / water - 1.0).abs() < 0.1,
        "at night foam has {foam} of the day's light, the water under it {water}"
    );
}

/// What the hour of `now` lays on the water of `v`: a top is lit from above,
/// and so is most of a sheet's wall (`water.wgsl`'s `LEAN`).
fn hours_light(v: Vertex, now: &Lighting) -> Vec3 {
    let own = cubara_render::materials::mean_color("water").expect("a texture");
    let kept = cubara_render::sky::water_share(now, own.into());
    let light = |n| kept * cubara_render::aggregate::water_light(n, now);
    let [up, side] = [Vec3::Y, Vec3::Z].map(light);
    match (v.face(), v.flow().0) {
        (Face::PosY, _) => up,
        (_, FALLING) => side,
        _ => side.lerp(up, 0.83),
    }
}

/// **All water is in the light of its cell** (`docs/LIGHT.md` sections 6.3 and
/// 9.2), and the foam on it too: that stands, that runs, over a step, that
/// falls. At level 12 it has the share of the hour's light that anything has
/// there; and where no daylight comes it is in the dark, which foam makes no
/// lighter, not at midnight either.
#[test]
fn running_water_is_in_the_light_of_its_cell() {
    let _gpu = gpu_lifecycle::lock();
    let Some(mut renderer) = renderer("running_water_is_in_the_light_of_its_cell") else {
        return;
    };
    // Every kind of it at the daylight `sky`: one of its corners, and what is
    // seen of it with nothing behind it but the sky.
    let mut seen = |hour, foam, sky| {
        renderer.set_hour(hour);
        let step = |v: Vertex| v.with_flow(3, 1).with_run(9).with_foam(foam);
        let step = sheet(Face::PosZ, [0; 3], step);
        let mut all = every_running(foam, [0; 3]);
        all.push(("over a step".into(), step, before([0; 3])));
        all.push((
            "still".into(),
            sheet(Face::PosY, [0; 3], |v| v),
            over([0; 3]),
        ));
        let seen = all.into_iter().map(|(what, mut node, (at, look))| {
            let water = &mut node.water.as_mut().expect("water").mesh.vertices;
            water.iter_mut().for_each(|v| *v = v.with_sky(sky, sky));
            let corner = water[0];
            // A [`pool`] is only eight blocks wide: from three over it one
            // sees the sky past its edge, from one over it nothing but water.
            let spreads = (SPREADING..SPREADING + 4).contains(&corner.flow().0);
            let eye = (at - DVec3::Y * if spreads { 2.0 } else { 0.0 }, look);
            let light = mean_light(&frame(&mut renderer, vec![node], eye, whole(1.0)));
            (what, corner, light)
        });
        seen.collect::<Vec<_>>()
    };
    // Six in the morning, when no colour is at its brightest, and midnight.
    for hour in [0.25, 0.0] {
        let now = cubara_render::Sky::at(hour);
        for foam in [0, MAX_FOAM] {
            let [open, shade, cave] = [15, 12, 0].map(|sky| seen(hour, foam, sky));
            for (i, (what, corner, open)) in open.into_iter().enumerate() {
                let what = format!("{what}, foam {foam}, hour {hour}");
                let full = hours_light(corner, &now);
                let dark = cubara_render::sky::dark(&now).min(full);
                // By night the share under leaves is nearer its square root.
                let night = now.heavens.expect("an hour has a sky").stars;
                let under = 0.8f32.powf(2.2 * 3.0);
                let shaded = (full * (under + (under.sqrt() - under) * night)).max(dark);
                let (shade, cave) = (shade[i].2, cave[i].2);
                for c in 0..3 {
                    let [full, shaded, dark] = [full, shaded, dark].map(|l| f64::from(l[c]));
                    // Between the two: also of what one sees the sky through.
                    let share = (shaded - dark) / (full - dark).max(1e-6);
                    let is = |seen: f64, wants: f64, at: &str| {
                        assert!(
                            (seen - wants).abs() < 0.0015 + 0.06 * wants,
                            "{what}, channel {c}: {at} it is {seen}, not {wants}"
                        );
                    };
                    is(
                        shade[c],
                        cave[c] + (open[c] - cave[c]) * share,
                        "in the shade",
                    );
                    if !matches!(corner.sheet(), Sheet::Strands | Sheet::Mist) {
                        is(cave[c], open[c] * dark / full, "in a cave");
                    }
                }
            }
        }
    }
}

/// The light on a sheet goes evenly from one corner to the next, as over the
/// ground beside it: half way it is half way, and not the light of either.
#[test]
fn the_light_on_a_sheet_goes_evenly_from_corner_to_corner() {
    let _gpu = gpu_lifecycle::lock();
    let Some(mut renderer) = renderer("the_light_on_a_sheet_goes_evenly_from_corner_to_corner")
    else {
        return;
    };
    renderer.set_hour(0.25);
    let mut seen = |of: fn(Vertex) -> u32| {
        let node = sheet(Face::PosY, [0; 3], |v| {
            river(1, 0)(v).with_foam(7).with_sky(of(v), of(v))
        });
        mean_light(&frame(&mut renderer, vec![node], over([0; 3]), whole(1.0)))
    };
    let (open, shade) = (seen(|_| 15), seen(|_| 12));
    let between = seen(|v| if v.x() == 0 { 12 } else { 15 });
    for c in 0..3 {
        let share = (between[c] - shade[c]) / (open[c] - shade[c]);
        assert!(
            (share - 0.5).abs() < 0.04,
            "channel {c}: {share} of the way"
        );
    }
}

/// Water in the shade turns to the light the level above shows, over the finest
/// level's band, as the land beside it does (`docs/LIGHT.md` section 6.2): that
/// stands and that runs.
#[test]
fn past_its_band_water_is_in_the_light_of_the_level_above() {
    let _gpu = gpu_lifecycle::lock();
    let Some(mut renderer) = renderer("past_its_band_water_is_in_the_light_of_the_level_above")
    else {
        return;
    };
    // The corners of a sheet are far off, so that is where its light is asked.
    let (passed, ahead) = ((1.0, 2.0), (1000.0, 2000.0));
    for foam in [None, Some(MAX_FOAM)] {
        let mut seen = |(sky, parent), band| {
            renderer.set_late_bands(MorphParams {
                bands: [Some(band), None, None, None],
                ..MorphParams::OFF
            });
            let node = sheet(Face::PosY, [0; 3], |v| {
                let v = v.with_sky(sky, parent);
                foam.map_or(v, |foam| river(1, 0)(v).with_foam(foam))
            });
            frame(&mut renderer, vec![node], over([0; 3]), whole(1.0))
        };
        let (open, shade) = (seen((15, 15), passed), seen((4, 4), passed));
        assert!(changed(&open, &shade) > 0.9, "foam {foam:?}: no shade");
        assert!(seen((4, 15), passed) == open, "foam {foam:?}: past it");
        assert!(seen((4, 15), ahead) == shade, "foam {foam:?}: before it");
    }
}

/// A wall of water stands as far beside its lattice plane as it is shifted:
/// one sixteenth of a block out it is in front of rock a thirty-second out,
/// and behind rock three; and one back, behind both.
#[test]
fn a_shifted_wall_stands_beside_its_plane() {
    let _gpu = gpu_lifecycle::lock();
    let Some(mut renderer) = renderer("a_shifted_wall_stands_beside_its_plane") else {
        return;
    };
    let mut seen = |out: u32, wall: Option<i32>| {
        // Under eight blocks wide at this cell: put where it fills the
        // frame, which sees x from -1.1 to 5.2 and y from -3.5 to 1.6 of
        // the plane.
        let mut nodes = vec![rock(0, [1, -2, 0], 1.0 / 32.0, out)];
        let water = falling(3, Sheet::Fall, 0);
        nodes.extend(wall.map(|z| sheet(Face::PosZ, [0; 3], |v| water(v).with_shift([0, z]))));
        frame(&mut renderer, nodes, before([0; 3]), NO_JOIN)
    };
    for (out, z, shows) in [
        (1, 1, true),
        (1, 0, false),
        (3, 1, false),
        (3, 2, true),
        (0, -1, false),
    ] {
        let water = changed(&seen(out, None), &seen(out, Some(z)));
        assert!(
            if shows { water > 0.9 } else { water == 0.0 },
            "rock {out}/32 out, shifted {z}: {water} of the wall shows"
        );
    }
}

/// Foam lies along the sides and in the corners of a cell beside which ground
/// stands out of the water, and nowhere else in it.
#[test]
fn foam_lies_where_the_water_meets_ground() {
    let _gpu = gpu_lifecycle::lock();
    let Some(mut renderer) = renderer("foam_lies_where_the_water_meets_ground") else {
        return;
    };
    renderer.set_water_look(WaterLook {
        edge: 1.0,
        streaks: 0.0,
        ..WaterLook::GAME
    });
    // One cell, from right over its middle: the view's right is +x.
    let eye = (DVec3::new(0.5, 1.0, 0.5001), Vec3::new(0.0, -1.0, -0.0001));
    let mut seen = |beside, clock| {
        let corners = [[0, 0], [1, 0], [1, 1], [0, 1]].map(|[z, x]| {
            Vertex::new(x, 0, z, 3, Face::PosY, 0)
                .with_flow(1, 0)
                .with_run(MAX_RUN)
                .with_beside(beside)
        });
        let mesh = Mesh {
            vertices: corners.into(),
            indices: vec![0, 1, 2, 0, 2, 3],
            ..Default::default()
        };
        let coarser = Vec::new();
        let water = sea_node(node(0), [0; 3], WaterMesh { mesh, coarser });
        let view = WaterView {
            clock,
            ..whole(1.0)
        };
        frame(&mut renderer, vec![water], eye, view)
    };
    // Foam comes and goes, in a corner of a few texels most of all.
    let clocks = [0.0, 1.7, 3.1, 5.3, 8.9];
    let bare = clocks.map(|clock| seen(0, clock));
    // How far from the middle a pixel is, in blocks, to the right and down.
    let per_block = f64::from(H) / (2.0 * (30.0f64).to_radians().tan());
    let place = |i: usize| {
        let at = |i: usize, of: u32| (i as f64 + 0.5 - f64::from(of) / 2.0) / per_block;
        [at(i % W as usize, W), at(i / W as usize, H)]
    };
    let sides = [[-1.0, 0.0], [1.0, 0.0], [0.0, -1.0], [0.0, 1.0]];
    let corners = [[-1.0, -1.0], [1.0, -1.0], [-1.0, 1.0], [1.0, 1.0]];
    for (bit, toward) in sides.into_iter().chain(corners).enumerate() {
        let foamy = clocks.map(|clock| seen(1 << bit, clock));
        let foam: Vec<[f64; 2]> = std::iter::zip(&bare, &foamy)
            .flat_map(|(a, b)| {
                std::iter::zip(a.as_chunks::<4>().0, b.as_chunks::<4>().0).enumerate()
            })
            .filter(|(_, (a, b))| a[0].abs_diff(b[0]) > 8)
            .map(|(i, _)| place(i))
            .collect();
        assert!(foam.len() > 20, "beside {toward:?}: {} pixels", foam.len());
        // Five texels wide, by the game's look.
        let near = |at: &[f64; 2]| {
            std::iter::zip(at, toward).all(|(at, toward)| toward == 0.0 || at * toward > 0.5 - 0.34)
        };
        assert!(foam.iter().all(near), "beside {toward:?}: foam elsewhere");
    }
}
