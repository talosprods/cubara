//! The drops that jump up where water falls (`docs/WATER_FLOW.md` section 7.7),
//! on screen: each comes down where the water is, one clock is one picture, and
//! there are none far off, none where nothing falls, and none unless asked for.

#[path = "common/gpu_lifecycle.rs"]
mod gpu_lifecycle;
#[path = "common/pool.rs"]
mod pool;
use pool::{differing, sea_frame, sea_node, sea_quad_at, NO_JOIN};

use cubara_render::drops::{DROPS_FAR, DROPS_NEAR};
use cubara_render::{CameraPose, NodeId, Renderer, WaterView};
use cubara_voxel::stream::{Splash, SplashKind, HIGHEST_FALL};
use cubara_voxel::water::{WaterLook, CLOCK_SECONDS, MAX_DROPS};
use glam::{DVec3, Vec3};

const W: u32 = 240;
const H: u32 = 240;
/// Where the water of the test's node stands, and its middle.
const SURFACE: u32 = 8;
const MIDDLE: [f64; 3] = [8.0, SURFACE as f64, 8.0];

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

const NODE: NodeId = NodeId {
    level: 0,
    pos: [0; 3],
};

/// The node's calm water, and in its middle `n` splashes of `kind`.
fn put(renderer: &mut Renderer, kind: SplashKind, n: usize) {
    put_in(renderer, kind, n, 15);
}

/// The same where `sky` of the daylight reaches them.
fn put_in(renderer: &mut Renderer, kind: SplashKind, n: usize, sky: u8) {
    let mut water = sea_quad_at(SURFACE, Vec::new());
    water.mesh.splashes = (0..n)
        .map(|i| Splash {
            at: [8 * 16 + i as i32, SURFACE as i32 * 16, 8 * 16],
            looks: i as u32 % 4,
            kind,
            sky,
        })
        .collect();
    renderer.clear_nodes();
    renderer.apply_node_updates([], [sea_node(NODE, [0; 3], water)]);
}

fn drops(clock: f64) -> WaterView {
    WaterView {
        clock,
        drops: true,
        ..NO_JOIN
    }
}

/// The frame from `away` blocks beside the middle and level with the water,
/// whose top is then a line.
fn from(renderer: &mut Renderer, away: f64, view: WaterView) -> Vec<u8> {
    renderer.set_water_view(view);
    let eye = DVec3::from(MIDDLE) + DVec3::new(0.0, 0.0, away);
    let look_dir = Vec3::NEG_Z;
    sea_frame(renderer, CameraPose { eye, look_dir })
}

/// The middle of the pixels that differ, in blocks right of and over the middle
/// of the picture, `away` blocks from the eye. `None` where nothing does.
fn middle(a: &[u8], b: &[u8], away: f64) -> Option<[f64; 2]> {
    let (a, b) = (a.as_chunks::<4>().0, b.as_chunks::<4>().0);
    let other = a.iter().zip(b).enumerate().filter(|(_, (a, b))| a != b);
    let at: Vec<[f64; 2]> = other
        .map(|(i, _)| [(i as u32 % W) as f64 + 0.5, (i as u32 / W) as f64 + 0.5])
        .collect();
    let n = at.len() as f64;
    let mean = |k: usize| at.iter().map(|p| p[k]).sum::<f64>() / n;
    // The view is 60 degrees high.
    let block = f64::from(H) / (2.0 * away * 30f64.to_radians().tan());
    (!at.is_empty()).then(|| {
        [
            (mean(0) - f64::from(W) / 2.0) / block,
            (f64::from(H) / 2.0 - mean(1)) / block,
        ]
    })
}

/// How a drop goes, frame after frame at 100 a second: every throw goes up from
/// the water, no higher than it may, and it is gone only once it is in the
/// water again -- or, over an edge, on the ground below it.
#[test]
fn a_drop_goes_up_and_comes_back_into_the_water() {
    let _gpu = gpu_lifecycle::lock();
    let Some(mut renderer) = renderer("a_drop_goes_up_and_comes_back_into_the_water") else {
        return;
    };
    renderer.set_water_look(WaterLook {
        drops: 1,
        ..WaterLook::GAME
    });
    let high = f64::from(WaterLook::GAME.drops_high);
    let foot = |blocks| SplashKind::Foot { blocks };
    let lip = SplashKind::Lip {
        half_blocks: Some(6),
    };
    let away = 3.5;
    // How high the highest may go, and how far below the water it lands.
    let all = [
        (foot(1), 0.4 * high, 0.0),
        (foot(HIGHEST_FALL), high, 0.0),
        (lip, 0.25 * high, 3.0),
    ];
    for (kind, most, below) in all {
        put(&mut renderer, kind, 1);
        // The ground under the lip is out of the picture's middle: look lower.
        let bare: Vec<Vec<u8>> = vec![from(&mut renderer, away, NO_JOIN)];
        let (mut throws, mut highest) = (0, f64::MIN);
        let mut last: Option<[f64; 2]> = None;
        // A drop's throws are at least 1.14 s apart: some ten of them.
        for i in 0..1200 {
            let view = drops(f64::from(i) / 100.0);
            let seen = middle(&from(&mut renderer, away, view), &bare[0], away);
            match (last, seen) {
                (None, Some([_, y])) if i > 0 => {
                    assert!(y.abs() < 0.12, "{kind:?}: starts {y} over the water");
                    throws += 1;
                }
                (Some([_, y]), None) => {
                    // The last seen of it is up to a twelfth of a second old,
                    // for it goes to nothing on its way in, and the picture
                    // ends two blocks under the water.
                    let ends = f64::max(-below, -2.0);
                    let step = 0.12 + 0.08 * (2.0 * 16.0 * (most - ends)).sqrt();
                    assert!(
                        (y - ends).abs() < step,
                        "{kind:?}: gone at {y} over the water"
                    );
                }
                (Some([x, y]), Some([on, up])) => {
                    let fast = 0.03 + 0.01 * (2.0 * 16.0 * (most + below)).sqrt();
                    assert!((x - on).abs() < 0.05, "{kind:?}: {x} to {on}");
                    assert!((y - up).abs() < fast, "{kind:?}: {y} to {up}");
                }
                _ => {}
            }
            highest = highest.max(seen.map_or(f64::MIN, |p| p[1]));
            last = seen;
        }
        assert!(throws >= 6, "{kind:?}: {throws} throws seen");
        // One that flies toward the eye is seen up to a quarter larger.
        assert!(
            highest < 1.25 * most + 0.05,
            "{kind:?}: {highest} of {most}"
        );
        assert!(highest > 0.4 * most, "{kind:?}: {highest} of {most}");
    }
}

/// Two frames of one clock are the same frame, to the byte and whatever was
/// drawn between them, and the clock starts again unseen. Another moment is
/// another frame.
#[test]
fn one_clock_is_one_picture() {
    let _gpu = gpu_lifecycle::lock();
    let Some(mut renderer) = renderer("one_clock_is_one_picture") else {
        return;
    };
    put(&mut renderer, SplashKind::Foot { blocks: 4 }, 8);
    let mut at = |clock| from(&mut renderer, 5.0, drops(clock));
    let first = at(1.25);
    assert!(differing(&first, &at(1.5)) > 20, "the drops stand still");
    assert_eq!(differing(&first, &at(1.25)), 0);
    assert_eq!(differing(&first, &at(1.25 + CLOCK_SECONDS)), 0);
    // Over the clock's start they go on: no more changes there than elsewhere.
    let step = 1.0 / 256.0;
    let over_the_start = differing(&at(CLOCK_SECONDS - step), &at(0.0));
    let elsewhere = differing(&at(100.0 - step), &at(100.0));
    assert!(elsewhere > 0);
    assert!(
        over_the_start < 2 * elsewhere + 40,
        "{over_the_start} pixels change where the clock starts again, {elsewhere} elsewhere"
    );
}

/// The share of the drawn frames in which any drop is seen from `away`.
fn seen(renderer: &mut Renderer, away: f64) -> usize {
    let bare = from(renderer, away, NO_JOIN);
    let clocks = (0..12).map(|i| f64::from(i) * 0.37);
    clocks
        .map(|clock| differing(&from(renderer, away, drops(clock)), &bare))
        .sum()
}

/// Past forty blocks there is no drop, up to there there are, and from sixteen
/// on they are fewer than their size alone would make them.
#[test]
fn no_drop_is_seen_past_forty_blocks() {
    let _gpu = gpu_lifecycle::lock();
    let Some(mut renderer) = renderer("no_drop_is_seen_past_forty_blocks") else {
        return;
    };
    renderer.set_water_look(WaterLook {
        drops: MAX_DROPS,
        ..WaterLook::GAME
    });
    put(&mut renderer, SplashKind::Foot { blocks: 4 }, 16);
    let far = f64::from(DROPS_FAR);
    // Half a block further than any of the splashes is from the middle.
    assert_eq!(seen(&mut renderer, far + 0.5), 0);
    // The node is still near enough to be asked: this is the drops' own limit.
    assert_eq!(seen(&mut renderer, far + 7.0), 0);
    assert!(seen(&mut renderer, far - 4.0) > 0);
    let area = |away: f64, n: usize| n as f64 * away * away;
    let near = f64::from(DROPS_NEAR);
    let close = area(near - 2.0, seen(&mut renderer, near - 2.0));
    let off = area(30.0, seen(&mut renderer, 30.0));
    assert!(off < 0.7 * close, "{off} at 30 blocks, {close} at 14");
}

/// Water from which nothing falls is drawn with the drops on as with them off,
/// to the byte, and so is a fall whose drops nobody asked for or whose water is
/// not drawn, or that is gone.
#[test]
fn where_nothing_falls_nothing_changes() {
    let _gpu = gpu_lifecycle::lock();
    let Some(mut renderer) = renderer("where_nothing_falls_nothing_changes") else {
        return;
    };
    let foot = SplashKind::Foot { blocks: 4 };
    put(&mut renderer, foot, 0);
    assert_eq!(seen(&mut renderer, 5.0), 0, "a lake has drops");
    put(&mut renderer, foot, 8);
    assert!(seen(&mut renderer, 5.0) > 0);
    let quiet = WaterView {
        drops: false,
        ..drops(1.25)
    };
    let off = from(&mut renderer, 5.0, quiet);
    assert_eq!(differing(&off, &from(&mut renderer, 5.0, NO_JOIN)), 0);

    // A coarser node comes over it with water of its own: the fine water is not
    // drawn, nor are its drops.
    let coarse = NodeId {
        level: 1,
        pos: [0; 3],
    };
    let mut water = sea_quad_at(SURFACE, vec![coarse]);
    water.mesh.splashes = vec![Splash {
        at: [128; 3],
        looks: 0,
        kind: foot,
        sky: 15,
    }];
    let fine = sea_node(NODE, [0; 3], water);
    let over = sea_node(coarse, [0; 3], sea_quad_at(SURFACE, Vec::new()));
    renderer.clear_nodes();
    renderer.apply_node_updates([], [fine]);
    assert!(seen(&mut renderer, 5.0) > 0);
    renderer.apply_node_updates([], [over]);
    assert_eq!(seen(&mut renderer, 5.0), 0, "drops of water not drawn");

    // The same chunk meshed anew, its fall gone.
    put(&mut renderer, foot, 8);
    assert!(seen(&mut renderer, 5.0) > 0);
    let calm = sea_node(NODE, [0; 3], sea_quad_at(SURFACE, Vec::new()));
    renderer.apply_node_updates([], [calm]);
    assert_eq!(seen(&mut renderer, 5.0), 0, "drops of a fall that is gone");
}

/// The drops go dark with the water: none glows at night.
#[test]
fn drops_are_as_dark_as_the_night() {
    let _gpu = gpu_lifecycle::lock();
    let Some(mut renderer) = renderer("drops_are_as_dark_as_the_night") else {
        return;
    };
    put(&mut renderer, SplashKind::Foot { blocks: 4 }, 16);
    // The brightest of the pixels that are drops, noon over midnight.
    let [noon, night] = [0.5, 0.0].map(|hour| {
        renderer.set_hour(hour);
        let bare = from(&mut renderer, 3.0, NO_JOIN);
        let shot = from(&mut renderer, 3.0, drops(1.25));
        let (shot, bare) = (shot.as_chunks::<4>().0, bare.as_chunks::<4>().0);
        let theirs = shot.iter().zip(bare).filter(|(a, b)| a != b);
        theirs.map(|(p, _)| p[1]).max().expect("drops")
    });
    assert!(noon > 180, "{noon} at noon");
    assert!(night < noon / 2, "{night} at midnight, {noon} at noon");
}

/// At noon under rock they are as dark as the water there.
#[test]
fn drops_are_as_dark_as_the_place_they_are_in() {
    let _gpu = gpu_lifecycle::lock();
    let Some(mut renderer) = renderer("drops_are_as_dark_as_the_place_they_are_in") else {
        return;
    };
    renderer.set_hour(0.5);
    let [open, cave] = [15, 0].map(|sky| {
        put_in(&mut renderer, SplashKind::Foot { blocks: 4 }, 16, sky);
        let bare = from(&mut renderer, 3.0, NO_JOIN);
        let shot = from(&mut renderer, 3.0, drops(1.25));
        let (shot, bare) = (shot.as_chunks::<4>().0, bare.as_chunks::<4>().0);
        let theirs = shot.iter().zip(bare).filter(|(a, b)| a != b);
        theirs.map(|(p, _)| p[1]).max().expect("drops")
    });
    assert!(cave < open / 2, "{cave} under rock, {open} in the open");
}

/// Ground between the eye and the drops hides them.
#[test]
fn ground_hides_drops() {
    let _gpu = gpu_lifecycle::lock();
    let Some(mut renderer) = renderer("ground_hides_drops") else {
        return;
    };
    put(&mut renderer, SplashKind::Foot { blocks: 4 }, 16);
    assert!(seen(&mut renderer, 5.0) > 0);
    // A wall two blocks in front of them, wider and higher than the view.
    let corner = |x, y| {
        let z = 8 + 2;
        cubara_voxel::Vertex::new(x, y, z, 3, cubara_voxel::Face::PosZ, 0, 0, 0)
    };
    let mut mesh = cubara_voxel::Mesh {
        vertices: vec![corner(0, 0), corner(16, 0), corner(16, 16), corner(0, 16)],
        indices: vec![0, 1, 2, 2, 3, 0],
        ..Default::default()
    };
    mesh.group_by_face();
    let wall = cubara_render::MeshedNode {
        mesh,
        water: None,
        local_aabb: cubara_render::culling::Aabb::new(Vec3::ZERO, Vec3::splat(16.0)),
        ..sea_node(
            NodeId {
                pos: [1, 0, 0],
                ..NODE
            },
            [0; 3],
            sea_quad_at(1, Vec::new()),
        )
    };
    renderer.apply_node_updates([], [wall]);
    assert_eq!(seen(&mut renderer, 5.0), 0, "drops through the ground");
}
