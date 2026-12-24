//! Water that runs, on screen (`docs/WATER_FLOW.md` section 7.3): which way
//! and how fast it goes, that it never jumps, and what a fall and foam are
//! drawn as. Each is asked of a frame of the window's own renderer; the
//! pictures themselves are pinned in `golden.rs`.

#[path = "common/gpu_lifecycle.rs"]
mod gpu_lifecycle;
#[path = "common/pool.rs"]
mod pool;
use pool::{sea_frame, sea_node, sea_quad, whole, NO_JOIN};

use cubara_render::{CameraPose, MeshedNode, NodeId, Renderer, WaterMesh, WaterView};
use cubara_voxel::water::{WaterLook, FALLING, FLOW, MAX_FOAM, STILL};
use cubara_voxel::{Face, Mesh, Vertex};
use glam::{DVec3, Vec3};

const W: u32 = 160;
const H: u32 = 120;
/// How wide a sheet is, past everything an eye over its middle sees.
const SHEET: i32 = 1000;
/// How many blocks a cell of a sheet is: a vertex holds a place up to 255
/// (`cubara_voxel::Vertex`), so a sheet is [`CELLS`] cells of four blocks.
const CELL: i32 = 4;
const CELLS: u32 = (SHEET / CELL) as u32;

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
/// the mesher winds a face: as it runs, its foam, and whether it is drawn out
/// of its plane.
fn sheet(
    face: Face,
    middle: [i32; 3],
    (way, speed): (u32, u32),
    foam: u32,
    push: bool,
) -> MeshedNode {
    let far = CELLS;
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
    let vertices = vertices.into_iter().map(|[x, y, z]| {
        Vertex::new(x, y, z, 3, face, 0)
            .with_flow(way, speed)
            .with_foam(foam)
            .with_push(push)
    });
    let mesh = Mesh {
        vertices: vertices.collect(),
        indices: vec![0, 1, 2, 0, 2, 3],
        ..Default::default()
    };
    let coarser = Vec::new();
    MeshedNode {
        scale: CELL as f32,
        ..sea_node(node(0), origin, WaterMesh { mesh, coarser })
    }
}

/// A wall of `layer` toward +z, [`CELLS`] cells of `cell` blocks wide and
/// high round `middle`, `out` cells in front of the plane through it.
fn rock(layer: u32, middle: [i32; 3], cell: f32, out: u32) -> MeshedNode {
    let reach = (CELLS as f32 * cell / 2.0) as i32;
    let far = CELLS;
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

/// Each way water can run, as a sheet and an eye close over it: a fall is a
/// wall, seen from in front.
fn running(way: u32, middle: [i32; 3]) -> (MeshedNode, (DVec3, Vec3)) {
    let speed = way % 4;
    let at = DVec3::from(middle.map(f64::from));
    if way == FALLING {
        let node = sheet(Face::PosZ, middle, (way, speed), MAX_FOAM, false);
        let eye = at + DVec3::new(0.3, 0.2, 3.0);
        (node, (eye, Vec3::new(0.3, -0.2, -1.0)))
    } else {
        let node = sheet(Face::PosY, middle, (way, speed), MAX_FOAM, false);
        let eye = at + DVec3::new(0.3, 3.0, 0.2);
        (node, (eye, Vec3::new(0.3, -1.0, 0.2)))
    }
}

/// The water goes the way its face names at the speed it names: an eye that
/// drifts along with it sees it stand, and one that stays sees it move.
#[test]
fn an_eye_that_drifts_with_the_water_sees_it_stand() {
    let _gpu = gpu_lifecycle::lock();
    let Some(mut renderer) = renderer("an_eye_that_drifts_with_the_water_sees_it_stand") else {
        return;
    };
    // At no speed a whole number of blocks, which would look like none.
    let view = |clock| WaterView { clock, ..NO_JOIN };
    let clock = 0.4;
    for way in 1..=FALLING {
        let mut seen_from = |drift: DVec3, clock| {
            let (node, (eye, look)) = running(way, [0; 3]);
            frame(&mut renderer, vec![node], (eye + drift, look), view(clock))
        };
        let [x, z] = FLOW[way as usize].map(f64::from);
        let along = match way {
            FALLING => DVec3::NEG_Y,
            _ => DVec3::new(x, 0.0, z),
        };
        let speed = WaterLook::GAME.speeds[way as usize % 4];
        let start = seen_from(DVec3::ZERO, 0.0);
        let along = changed(&start, &seen_from(along * f64::from(speed) * clock, clock));
        let stayed = changed(&start, &seen_from(DVec3::ZERO, clock));
        assert!(along < 0.02, "way {way}: {along} of the water moved");
        assert!(stayed > 0.2, "way {way}: only {stayed} of it moves at all");
    }
}

/// `docs/WATER_FLOW.md` T33: the pattern lies in the world, so it stays where
/// it is when the anchor every place is measured from moves, whichever way
/// the water runs.
#[test]
fn the_water_does_not_jump_when_the_anchor_moves() {
    let _gpu = gpu_lifecycle::lock();
    let Some(mut renderer) = renderer("the_water_does_not_jump_when_the_anchor_moves") else {
        return;
    };
    // A place both the origin and the next line of the anchor's grid serve:
    // whichever the renderer comes from, it keeps.
    let middle = [2100, 0, 2100];
    let grid = f64::from(cubara_render::anchor::ANCHOR_GRID);
    let view = WaterView {
        clock: 0.4,
        ..NO_JOIN
    };
    for way in 1..=FALLING {
        let mut come_from = |place: DVec3| {
            let (sheet, eye) = running(way, middle);
            frame(&mut renderer, Vec::new(), (place, Vec3::X), view);
            let frame = frame(&mut renderer, vec![sheet], eye, view);
            (renderer.anchor(), frame)
        };
        let (origin, here) = come_from(DVec3::ZERO);
        let (next, there) = come_from(DVec3::new(grid, 0.0, grid));
        let line = grid as i32;
        assert_eq!((origin, next), ([0; 3], [line, 0, line]));
        let moved = changed(&here, &there);
        assert!(moved < 0.02, "way {way}: {moved} of the water jumped");
    }
}

/// A sea or a lake is the same picture at every clock, to the byte, with
/// foam on it too.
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
                *v = v.with_flow(STILL, 3).with_foam(foam);
            }
            let node = sea_node(node(0), [0; 3], water);
            let eye = (DVec3::new(8.0, 11.0, 8.0), Vec3::new(0.3, -1.0, 0.2));
            frame(
                &mut renderer,
                vec![node],
                eye,
                WaterView { clock, ..NO_JOIN },
            )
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

/// A sheet of falling water lets through the share of light its look names,
/// from rock just behind it and from rock far behind alike. A wall of water
/// that stands goes by the way through to the rock, as the sea does.
#[test]
fn a_fall_is_as_clear_whatever_stands_behind_it() {
    let _gpu = gpu_lifecycle::lock();
    let Some(mut renderer) = renderer("a_fall_is_as_clear_whatever_stands_behind_it") else {
        return;
    };
    let eye = (DVec3::new(0.3, 0.2, 3.0), Vec3::new(0.3, -0.2, -1.0));
    let mut look_at = |look, flow, behind: Option<i32>, water: bool| {
        renderer.set_water_look(look);
        let mut nodes = Vec::new();
        nodes.extend(behind.map(|blocks| rock(0, [0, 0, -blocks], 1.0, 0)));
        nodes.extend(water.then(|| sheet(Face::PosZ, [0; 3], flow, 0, false)));
        mean_light(&frame(&mut renderer, nodes, eye, NO_JOIN))
    };
    let game = WaterLook::GAME;
    let solid = WaterLook {
        fall_alpha: Some(1.0),
        ..game
    };
    let falls = (FALLING, 3);
    let water = look_at(solid, falls, None, true);
    for behind in [2, 40] {
        let bare = look_at(game, falls, Some(behind), false);
        let seen = look_at(game, falls, Some(behind), true);
        let share = f64::from(game.fall_alpha.expect("the game's falls have their own"));
        for c in 0..3 {
            let expected = bare[c] * (1.0 - share) + water[c] * share;
            assert!(
                (seen[c] - expected).abs() < 0.01,
                "rock {behind} behind, channel {c}: {} and not {expected}",
                seen[c]
            );
        }
    }
    let mut through = |blocks| look_at(game, (STILL, 0), Some(blocks), true)[0];
    let (near, far) = (through(2), through(40));
    assert!(
        near - far > 0.02,
        "a wall of still water is as clear over 2 blocks as over 40 ({near}, \
         {far}): this could not tell a fall's rule from the sea's"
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
    let before = (DVec3::new(0.3, 0.2, 3.0), Vec3::new(0.3, -0.2, -1.0));
    let behind = (DVec3::new(0.3, 0.2, -3.0), Vec3::new(0.3, -0.2, 1.0));
    let above = (DVec3::new(0.3, 3.0, 0.2), Vec3::new(0.3, -1.0, 0.2));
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
            let water = water.then(|| sheet(face, [0; 3], (way, 0), 2, false));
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

/// Foam whitens the water by as much of its tile as it covers, from afar as
/// from close by: the tile's small copies are means of it, and the colour is
/// linear in it.
#[test]
fn foam_is_as_white_from_afar_as_from_near() {
    let _gpu = gpu_lifecycle::lock();
    let Some(mut renderer) = renderer("foam_is_as_white_from_afar_as_from_near") else {
        return;
    };
    // Opaque, so the water's colour is all there is to see.
    let view = whole(1.0);
    let mut whitened = |height: f64, foam| {
        let node = sheet(Face::PosY, [0; 3], (1, 0), foam, false);
        let eye = (DVec3::new(0.3, height, 0.2), Vec3::new(0.05, -1.0, 0.02));
        mean_light(&frame(&mut renderer, vec![node], eye, view))[0]
    };
    // How much of each foam's tile it covers.
    let tile = WaterLook::GAME.tile.textures().expect("its own");
    let covers = tile.map(|name| {
        let texels = cubara_render::load_icon(name).expect("a tile");
        let alpha = texels.as_chunks::<4>().0.iter().map(|t| f64::from(t[3]));
        alpha.sum::<f64>() / 255.0 / 256.0
    });
    let mut whitest = [0.0; 2];
    for (at, height) in [6.0, 60.0].into_iter().enumerate() {
        let bare = whitened(height, 0);
        let foams = [1, 2, 3].map(|foam| whitened(height, foam) - bare);
        whitest[at] = foams[2];
        for (foam, covers) in foams.into_iter().zip(covers.map(|c| c / covers[2])) {
            let expected = foams[2] * covers;
            assert!(
                (foam - expected).abs() < 0.03 * foams[2],
                "{height} up: {covers} of the most foam whitens by {foam} and not {expected}"
            );
        }
    }
    let [near, far] = whitest;
    assert!(near > 0.2, "foam whitens the water by {near}");
    assert!((far / near - 1.0).abs() < 0.05, "{far} from afar, {near}");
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
        let node = sheet(Face::PosY, [0; 3], (1, 0), foam, false);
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

/// A pushed wall of water stands a sixteenth of a block out of its plane: in
/// front of rock a thirty-second out, and behind rock three.
#[test]
fn a_pushed_wall_is_seen_before_rock_in_its_plane() {
    let _gpu = gpu_lifecycle::lock();
    let Some(mut renderer) = renderer("a_pushed_wall_is_seen_before_rock_in_its_plane") else {
        return;
    };
    let eye = (DVec3::new(0.3, 0.2, 3.0), Vec3::new(0.3, -0.2, -1.0));
    let mut seen = |out: u32, wall: Option<bool>| {
        // Under eight blocks wide at this cell: put where it fills the
        // frame, which sees x from -1.1 to 5.2 and y from -3.5 to 1.6 of
        // the plane.
        let mut nodes = vec![rock(0, [1, -2, 0], 1.0 / 32.0, out)];
        nodes.extend(wall.map(|push| sheet(Face::PosZ, [0; 3], (FALLING, 3), MAX_FOAM, push)));
        frame(&mut renderer, nodes, eye, NO_JOIN)
    };
    for (out, push, shows) in [
        (1, true, true),
        (1, false, false),
        (3, true, false),
        (3, false, false),
    ] {
        let water = changed(&seen(out, None), &seen(out, Some(push)));
        assert!(
            if shows { water > 0.9 } else { water == 0.0 },
            "rock {out}/32 out, push {push}: {water} of the wall shows"
        );
    }
}
