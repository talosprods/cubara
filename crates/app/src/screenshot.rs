//! Headless single-frame screenshot, for visual verification without a window.
//!
//! A thin wrapper over [`cubara_render::headless::render`] — the same code the
//! golden-image tests use, which in turn goes through the one scene-render path the
//! window uses (`ARCHITECTURE.md` Rule 5). This file deliberately contains no
//! rendering of its own; when it did, it drifted from the game and stopped proving
//! anything.
//!
//! Run with: `cargo run --release -- --screenshot out.png`, or from a place:
//! `--screenshot out.png --eye X,Y,Z --look DX,DY,DZ [--radius N] [--size WxH]
//! [--far-quad-scale F] [--dirt-color RRGGBB] [--canyon-floor drawn|river|green|dry]`,
//! or from where a player standing on block column
//! `X,Z` has their eye ([`standing_eye`]), at the game's own render distance
//! unless `--radius` says otherwise: `--screenshot out.png --stand X,Z
//! [--look DX,DY,DZ] [--radius N] [--size WxH]`. `--time` with several times
//! gives one numbered picture each, from the one scene.

use cubara_render::materials::TextureLayers;
use cubara_render::{headless, load_registry, Lighting, Shot};
use cubara_sim::physics::EYE_HEIGHT;
use cubara_voxel::{ChunkCoord, Fixed};
use cubara_world::canyon::floor::{FloorKind, Floors};
use cubara_world::map::maps::Maps;
use cubara_world::mesh::{mesh_nodes_at_rest, mesh_region};
use cubara_world::node::{desired_nodes_3d, schedule_for_radius};
use cubara_world::{World, WorldGen};

use crate::streaming::{to_meshed_node, VERTICAL_LOD_SQUASH};

/// Where a screenshot looks from. `None` is the default shot: the orbit over
/// the old three-layer slab around the origin, as it always was.
#[derive(Clone, Copy, Debug)]
pub struct View {
    pub eye: [f32; 3],
    pub look: [f32; 3],
    /// Render distance in chunks.
    pub radius: i32,
    pub size: (u32, u32),
    /// The far terrain's quads, error bound and floor this many times as
    /// wide on screen as this PC's quality names them
    /// (`far_streaming::far_view_scaled`): the game's
    /// (`far_streaming::FAR_QUAD_SCALE`) unless `--far-quad-scale` asked
    /// for another, to compare what it would look like (issue #422).
    pub far_quad_scale: f64,
    /// Whether the far terrain draws the world's trees (issue #433 item 1):
    /// yes, unless `--far-trees off` asks for bare far ground.
    pub far_trees: bool,
    /// `--canyon-floor` ([`parse_floors`]): the floors of the canyons, the game's
    /// unless asked otherwise.
    pub floors: Floors,
    /// `--dirt-color RRGGBB` (issue #493): the ground recoloured, at every
    /// level of detail alike, to compare candidates. The default is the game.
    pub palette: cubara_render::materials::Palette,
    /// How water that runs looks: the game's, or `--water-look`'s.
    pub water_look: cubara_voxel::WaterLook,
    /// Whether the picture is meshed in the light of the world: yes, unless
    /// `--light off` asks for the same build's world as it was before there
    /// was light, to lay the two side by side.
    pub light: bool,
}

/// The eye of a player standing on block column `(x, z)` (`--stand X,Z`):
/// over the middle of the column, [`EYE_HEIGHT`] above the top they stand
/// on -- the highest block of ground the sky sees there,
/// [`WorldGen::column_top`] (the surface block, or the floor of a pit), so
/// the feet are on that block's top face. Before trees and edits, like the
/// top itself: a column a trunk stands on puts the eye inside the trunk.
///
/// A pure function of the seed, so a stand names the same eye on every
/// machine -- the one the simulation settles a player at there
/// (`a_stand_is_where_the_simulation_stands_a_player`).
pub fn standing_eye(gen: &WorldGen, x: i32, z: i32) -> [f32; 3] {
    let feet = Fixed::from_blocks(gen.column_top(x, z) + 1);
    [x as f32 + 0.5, (feet + EYE_HEIGHT).to_f32(), z as f32 + 0.5]
}

/// `--canyon-floor`: which floors the canyons of a shot have
/// (`docs/PHASE3_ARCHITECTURE.md` §12.21.13), the one each draws (the game's) or one
/// kind for all.
pub fn parse_floors(text: &str) -> Option<Floors> {
    Some(match text {
        "drawn" => Floors::Drawn,
        "river" => Floors::All(FloorKind::River),
        "green" => Floors::All(FloorKind::Green),
        "dry" => Floors::All(FloorKind::Dry),
        _ => return None,
    })
}

/// The world a shot shows: the default seed's, with `floors` in its canyons.
pub fn world_with(floors: Floors) -> World {
    if floors == Floors::Drawn {
        return World::new();
    }
    let seed = cubara_world::DEFAULT_SEED;
    World::with_maps(
        seed,
        Maps::with_canyon_floors(cubara_world::maps_seed(seed), floors),
    )
}

/// `--starts 1,2,3`: what a new player of each of these worlds sees first, one picture
/// each beside `path` (`name-<seed>.png`), and a line about the place in
/// `name.txt`: the land, the height over the sea, how far the nearest water and tree
/// are, and how long the world took to open.
pub fn starts(
    path: &str,
    seeds: &[u64],
    view: View,
    paths: &crate::paths::SavePaths,
    hours: &[crate::day::Moment],
) {
    let blocks = cubara_server::assets::load_block_registry();
    let lands = cubara_server::assets::load_biome_registry(&blocks);
    let beside = std::path::Path::new(path);
    let stem = beside
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("start");
    let mut lines = String::new();
    for &seed in seeds {
        let began = std::time::Instant::now();
        let mut server = cubara_server::Server::over(cubara_server::assets::world(seed));
        server.open(std::path::Path::new("cubara-nonexistent-start-picture"));
        let took = began.elapsed().as_millis();
        // The two searches for a start, each over maps of its own: what a new world's
        // opening waits for, as it was and as it is.
        let fresh = || std::sync::Arc::new(cubara_server::assets::world(seed));
        let terrain = server.terrain.expect("assets are loaded");
        server.world = fresh();
        let clock = std::time::Instant::now();
        server.land_spawn();
        let was = clock.elapsed().as_millis();
        server.world = fresh();
        let clock = std::time::Instant::now();
        let mut spent = cubara_world::start::Spent::default();
        cubara_world::start::find_spending(&server.world, &lands, terrain, &mut spent);
        let is = clock.elapsed().as_millis();
        let (regions, asked) = (spent.regions(), spent.asked);
        server.world = fresh();
        let player = server
            .local
            .and_then(|who| server.sim.get(who))
            .expect("a local player");
        let [x, _, z] = player.pos.floor_block();
        let look = player.look_dir_f32();
        let (world, gen) = (&server.world, server.world.worldgen());
        let land = gen
            .biome_at(x, z)
            .map_or("none", |id| lands.all()[usize::from(id.0)].name.as_str());
        // The nearest column of water, ring after ring, four blocks apart.
        let water = (0..=512).step_by(4).find(|&r| {
            (-r..=r).step_by(4).any(|d| {
                [[d, -r], [d, r], [-r, d], [r, d]]
                    .iter()
                    .any(|[dx, dz]| world.column(x + dx, z + dz).water_top.is_some())
            })
        });
        let tree = gen.trunk_within(x, z, 512);
        let far = |d: Option<i32>| d.map_or("over 512".into(), |d| d.to_string());
        lines += &format!(
            "seed {seed} | {land} | height {} | water {} | tree {} | at {x},{z} | yaw {:.0} pitch {:.0} | opened in {took} ms | search was {was} ms, is {is} ms | {regions} regions, {asked} asked\n",
            gen.surface_height(x, z) - cubara_world::SEA_LEVEL,
            far(water),
            far(tree),
            f32::atan2(look.z, look.x).to_degrees(),
            look.y.asin().to_degrees(),
        );
        log::info!("{}", lines.lines().last().unwrap_or(""));
        let view = View {
            eye: standing_eye(gen, x, z),
            look: look.to_array(),
            ..view
        };
        let name = beside.with_file_name(format!("{stem}-{seed}.png"));
        let name = name.to_string_lossy().into_owned();
        // A size under 16 asks for the lines alone: where the starts are, and how long
        // the searches take.
        if view.size.0 >= 16 {
            run(&name, Some(view), None, paths, hours, Some(world));
        }
        std::fs::create_dir_all(beside.parent().unwrap_or(std::path::Path::new(".")))
            .expect("a folder for the lines");
        // After each, so a run that is cut short keeps what it made.
        std::fs::write(beside.with_file_name(format!("{stem}.txt")), &lines).expect("write lines");
    }
}

/// `--stand X,Z`: a block column, as two whole numbers.
pub fn parse_column(text: &str) -> Option<(i32, i32)> {
    let (x, z) = text.split_once(',')?;
    Some((x.trim().parse().ok()?, z.trim().parse().ok()?))
}

/// Fog for `shot`'s own `region_radius` -- not `streaming::render_radius_chunks()` (chunks; times 16 for blocks)
/// (the *window*'s fixed schedule), since `--screenshot --radius N` can ask
/// for a region smaller or larger than the game streams: reusing a fixed
/// number here would put fog past this shot's own meshed region exactly the
/// way `FAR_PLANE` put it past the window's, for a different fixed value.
/// A screenshot is meant to show what the game looks like, fog included --
/// without this, `--screenshot` was the one entry point the review found
/// where it never did.
fn shot_with_fog(shot: Shot) -> Shot {
    let radius_blocks = (shot.region_radius * 16) as f32;
    let (fog_start, fog_end) = Lighting::fog_range(radius_blocks);
    Shot {
        lighting: Lighting {
            fog_start,
            fog_end,
            ..Lighting::default()
        },
        ..shot
    }
}

/// The file of picture `i` of `of`: `path` for the only one, and otherwise
/// `path` with the picture's number before its ending (`out-000.png`).
fn numbered(path: &str, i: usize, of: usize) -> std::path::PathBuf {
    let path = std::path::Path::new(path);
    if of < 2 {
        return path.to_owned();
    }
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let end = path.extension().unwrap_or_default().to_string_lossy();
    path.with_file_name(format!("{stem}-{i:03}.{end}"))
}

/// One picture for each of `hours` (`--time`), from one built scene; without
/// an hour one in the light every screenshot had.
pub fn run(
    path: &str,
    view: Option<View>,
    menu: Option<String>,
    paths: &crate::paths::SavePaths,
    hours: &[crate::day::Moment],
    given: Option<&World>,
) {
    let floors = view.map_or(Floors::Drawn, |v| v.floors);
    let own;
    let world = match given {
        Some(world) => world,
        None => {
            own = cubara_server::assets::with_the_lands(world_with(floors));
            &own
        }
    };
    let structures = crate::lands::structures(true);
    let registry = load_registry().with_the_leaves_of(&structures);
    let layers = TextureLayers::from_registry(&registry);
    let layer_of = |name: &str| layers.layer_of(name);
    let blocks = cubara_world::TerrainBlocks::from_registry(&registry)
        .with_oak(&structures, &registry)
        .with_ores(&crate::game::load_ore_registry(), &registry);
    // This PC's quality, as the game would draw it: the far terrain's, and
    // whether the sky has clouds.
    let quality = crate::settings::load(&paths.settings)
        .unwrap_or_default()
        .far;
    // The far terrain, for a shot from an eye: what the player would see
    // beyond the voxels (`docs/PROPOSAL_FAR_VIEW.md`). The orbit frames the
    // voxel region from outside and gets none, as the bench's orbit does.
    let mut far = Vec::new();
    let mut far_params = None;
    let mut far_trees = false;
    let mut palette = cubara_render::materials::Palette::GAME;
    let mut water_look = cubara_voxel::WaterLook::GAME;
    let (shot, built) = match view {
        None => {
            let shot = Shot::default();
            let schedule = schedule_for_radius(shot.region_radius);
            let built = mesh_region(
                world,
                &registry,
                &layer_of,
                ChunkCoord::new(0, 0, 0),
                0..=2,
                &schedule,
                blocks,
            );
            (shot_with_fog(shot), built)
        }
        // The nodes the game streams around a player standing at `eye`.
        Some(v) => {
            let centre = ChunkCoord::from_world_pos(v.eye);
            // This PC's quality, as the game would draw it.
            let quality = crate::settings::load(&paths.settings)
                .unwrap_or_default()
                .far;
            let rings = crate::ring_schedule::Rings::at(quality, None);
            let schedule = cubara_world::node::schedule_within(rings.schedule(), v.radius);
            let nodes = desired_nodes_3d(centre, VERTICAL_LOD_SQUASH, &schedule);
            let land = v
                .light
                .then(|| cubara_world::light::FactsCache::new(blocks, &registry));
            let built =
                mesh_nodes_at_rest(world, &registry, &layer_of, nodes, blocks, land.as_ref());
            // Nothing morphs, and the shade under a wood is gone by the
            // finest ring's edge: as the game draws it.
            let (drawn, rings_bands) = crate::streaming::lod_bands(
                rings.schedule(),
                VERTICAL_LOD_SQUASH,
                false,
                cubara_render::Transition::Dither,
            );
            let shot = Shot {
                width: v.size.0,
                height: v.size.1,
                region_radius: v.radius,
                camera: Some((glam::Vec3::from(v.eye).as_dvec3(), glam::Vec3::from(v.look))),
                morph: Some(cubara_render::late::LateBands {
                    drawn,
                    schedule: rings_bands,
                }),
                ..Shot::default()
            };
            let (min, max) = cubara_world::node::covered_box_3d(centre, &schedule);
            let hole = cubara_world::far::Hole {
                min: min.map(|c| (c * 16) as f64),
                max: max.map(|c| (c * 16) as f64),
            };
            let eye = v.eye.map(|c| c as f64);
            if let Some(view) = crate::far_streaming::far_view_scaled(
                eye,
                v.size.1,
                Some(hole),
                quality,
                v.far_quad_scale,
            ) {
                // With the trees on it (issue #433 item 1), as the game
                // draws them.
                far = cubara_world::far::build_with(
                    world.worldgen(),
                    &view,
                    crate::far_trees::with_trees(blocks, &view, v.size.1).filter(|_| v.far_trees),
                );
                far_trees = v.far_trees;
            }
            far_params = Some(crate::far_streaming::to_far_params(
                hole,
                crate::lands::far_materials(world.worldgen(), &v.palette),
            ));
            palette = v.palette;
            water_look = v.water_look;
            // Fog where the drawn land ends, as in the game (#491): the
            // far terrain's edge, or the voxels' when none of it is drawn.
            let (fog_start, fog_end) = Lighting::fog_range(crate::streaming::drawn_reach(
                (v.radius * 16) as f32,
                if far.is_empty() {
                    0.0
                } else {
                    crate::far_streaming::FAR_VIEW_RADIUS
                },
            ));
            let shot = Shot {
                lighting: Lighting {
                    fog_start,
                    fog_end,
                    ..Lighting::default()
                },
                // The view of the water, as the game's frame asks for it
                // (#341): under it by the world's own blocks, and opaque by
                // the voxels' edge when the far terrain is drawn beyond it.
                water: cubara_render::WaterView {
                    under_water: crate::streaming::eye_under_water(
                        glam::DVec3::from(eye),
                        |[x, y, z]| world.is_water_at(x, y, z, blocks),
                    ),
                    depth: crate::streaming::eye_water_depth(glam::DVec3::from(eye), |[x, y, z]| {
                        world.is_water_at(x, y, z, blocks)
                    }),
                    join: (!far.is_empty()).then_some((v.radius * 16) as f32),
                    clock: 0.0,
                    drops: quality.shows_drops(),
                },
                ..shot
            };
            (shot, built)
        }
    };
    let looks = crate::game::floor_looks(&crate::game::load_item_registry(), &registry);
    let shot = Shot {
        menu,
        // For the torches that stand in the world.
        floor: headless::Floor {
            looks,
            ..Default::default()
        },
        ..shot
    };
    let meshed = built.into_iter().filter_map(to_meshed_node);
    let faces: Vec<_> = far.iter().map(crate::far_streaming::to_far_faces).collect();
    let patches: Vec<_> = far
        .iter()
        .zip(&faces)
        .map(|(p, f)| crate::far_streaming::to_far_patch(p, f))
        .collect();
    let trees: Vec<_> = far
        .iter()
        .flat_map(crate::far_trees::to_far_trees)
        .collect();
    let density = if far.is_empty() || !far_trees {
        Vec::new()
    } else {
        cubara_world::far_trees::density_in(world.worldgen(), blocks)
    };
    // `palette` recolours the voxels and the far ground alike (the far
    // colours above are replaced by the palette's inside).
    let (fog_start, fog_end) = (shot.lighting.fog_start, shot.lighting.fog_end);
    let mut lights: Vec<_> = hours.iter().map(|hour| hour.light(quality)).collect();
    if lights.is_empty() {
        lights.push(Lighting::default());
    }
    for light in &mut lights {
        (light.fog_start, light.fog_end) = (fog_start, fog_end);
    }
    let mut written = 0;
    let mut save = |frame: headless::Frame| {
        let path = numbered(path, written, lights.len());
        image::save_buffer(
            &path,
            &frame.pixels,
            frame.width,
            frame.height,
            image::ExtendedColorType::Rgba8,
        )
        .expect("write png");
        log::info!(
            "screenshot written to {} ({}x{})",
            path.display(),
            frame.width,
            frame.height
        );
        written += 1;
    };
    if headless::render_hours(
        meshed,
        &patches,
        far_params,
        headless::FarTreesShot::game(&trees, &density),
        shot,
        &palette,
        water_look,
        &lights,
        &mut save,
    )
    .is_none()
    {
        log::error!("no suitable GPU adapter — cannot render a screenshot");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cubara_voxel::FixedVec3;

    /// `--stand X,Z` shows what a player standing there sees only if its eye
    /// is the one the simulation gives them, so this asks the simulation: a
    /// real `Server`'s player, dropped onto the column from a block above
    /// the eye, lands with its eye exactly at `standing_eye` -- feet on the
    /// top face, `EYE_HEIGHT` over them, over the column's middle.
    ///
    /// Two columns, each pinning what the other cannot: the spawn, where the
    /// server itself puts a player on a column (so its `x`/`z` are the
    /// server's, not a re-derivation), and a pit, whose top is its floor and
    /// not the surface the cave carved away -- a stand on the surface height
    /// would hang in the air over it. Both are open to the sky, checked
    /// first, so a tree in the way fails as that and not as a wrong eye.
    #[test]
    fn a_stand_is_where_the_simulation_stands_a_player() {
        let mut server = cubara_server::Server::new();
        server.open(std::path::Path::new("cubara-nonexistent-stand-fixture"));
        let terrain = server.terrain.expect("assets are loaded");
        let gen = WorldGen::new(server.world.seed());
        let who = server.local.expect("a local player");
        let spawn = server.world_spawn().expect("a spawn");
        let [sx, _, sz] = spawn.floor_block();
        let open = |x: i32, z: i32, from: i32, to: i32| {
            (from..=to).all(|y| !server.world.is_solid_at(x, y, z, terrain))
        };
        // A pit by rule (`places::pits`: inland, wide), the first of them open
        // to the sky: the game's land has none within 32 blocks of the origin.
        let pit = cubara_world::places::pits(&gen, 16)
            .into_iter()
            .find(|&(x, z)| {
                let c = gen.column(x, z);
                c.top < c.surface && open(x, z, c.top + 1, c.surface + 4)
            })
            .expect("a pit open to the sky");

        let eye = standing_eye(&gen, sx, sz);
        assert_eq!(
            [eye[0], eye[2]],
            [spawn.x.to_f32(), spawn.z.to_f32()],
            "a stand on the spawn column is not where the server stands a player on it"
        );
        let columns = [(sx, sz), pit];
        for (x, z) in columns {
            let top = gen.column_top(x, z);
            assert!(open(x, z, top + 1, top + 5), "({x}, {z}): not open above");
        }
        for (x, z) in columns {
            let eye = standing_eye(&gen, x, z);
            let p = server.sim.player_mut(who);
            p.pos = FixedVec3::from_f32([eye[0], eye[1] + 1.0, eye[2]]);
            p.velocity = FixedVec3::ZERO;
            for _ in 0..120 {
                server.tick_sim(&cubara_sim::InputFrame::default());
            }
            let p = server.sim.get(who).expect("the player");
            assert!(p.on_ground, "({x}, {z}): never landed");
            assert_eq!(
                p.pos.to_f32(),
                eye,
                "({x}, {z}): the simulation stands a player with its eye elsewhere"
            );
        }
    }

    #[test]
    fn a_column_is_two_whole_numbers() {
        assert_eq!(parse_column("5376,3408"), Some((5376, 3408)));
        assert_eq!(parse_column(" -120 , 48 "), Some((-120, 48)));
        for bad in ["", "12", "1,2,3", "1.5,2", "x,2", "1,"] {
            assert_eq!(parse_column(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn several_pictures_are_numbered_and_one_is_not() {
        // Paths, not text: Windows writes the separator the other way.
        let name = |i, of| numbered("kept/a.png", i, of);
        assert_eq!(name(0, 1), std::path::Path::new("kept/a.png"));
        assert_eq!(name(0, 2), std::path::Path::new("kept/a-000.png"));
        assert_eq!(name(12, 200), std::path::Path::new("kept/a-012.png"));
    }

    #[test]
    fn shot_with_fog_stays_inside_its_own_region_regardless_of_radius() {
        // The bug class this exists to avoid repeating: a fixed fog range
        // reused across shots of different sizes lands outside a smaller
        // one's meshed geometry, same as `FAR_PLANE` did for the window.
        for region_radius in [3, 6, 32, 64] {
            let shot = shot_with_fog(Shot {
                region_radius,
                ..Shot::default()
            });
            let radius_blocks = (region_radius * 16) as f32;
            assert!(
                shot.lighting.fog_end < radius_blocks,
                "region_radius {region_radius}: fog_end must land inside this shot's own region"
            );
        }
    }
}

/// `--cliff KIND,BACK,UP`, for a look at the ore in a wall: the eye and the look.
pub fn cliff(text: &str) -> ([f32; 3], [f32; 3]) {
    let mut parts = text.split(',');
    let canyon = parts.next() == Some("canyon");
    let mut number = || -> i32 {
        parts
            .next()
            .and_then(|n| n.parse().ok())
            .expect("KIND,BACK,UP")
    };
    let (back, up) = (number(), number());
    let world = cubara_server::assets::with_the_lands(world_with(Floors::Drawn));
    let structures = crate::lands::structures(true);
    let registry = load_registry().with_the_leaves_of(&structures);
    let blocks = cubara_world::TerrainBlocks::from_registry(&registry)
        .with_oak(&structures, &registry)
        .with_ores(&crate::game::load_ore_registry(), &registry);
    let iron = registry.id_of("cubara:iron_ore").expect("iron ore");
    let mut rock = vec![registry.id_of("cubara:stone").expect("stone"), iron];
    rock.extend((1..=11).filter_map(|i| registry.id_of(&format!("cubara:rock_{i}"))));
    let gen = world.worldgen();
    let (cx, cz) = if canyon {
        (-24062, 25529)
    } else {
        (2336, 7522)
    };
    for ring in 0..260i32 {
        for i in -ring..=ring {
            for j in -ring..=ring {
                if i.abs().max(j.abs()) != ring {
                    continue;
                }
                let (x, z) = (cx + i * 32, cz + j * 32);
                let foot = gen.surface_height(x, z);
                for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                    let top = gen.surface_height(x + dx * 8, z + dz * 8);
                    if top - foot < 28 {
                        continue;
                    }
                    let open = |s: i32| gen.surface_height(x - dx * s, z - dz * s) < foot + up - 3;
                    if !(1..=420).step_by(9).all(|s| s > back || open(s))
                        || !(0..60).step_by(6).all(|s| s > back || open(s))
                    {
                        continue;
                    }
                    // The face: along the wall and up, the first solid block one meets.
                    let (mut stone, mut ore, mut other) = (0, 0, 0);
                    for along in -12..12 {
                        for y in foot + 3..foot + 27 {
                            let first = (0..24).find_map(|s| {
                                gen.block_at(
                                    x + dx * s + dz * along,
                                    y,
                                    z + dz * s + dx * along,
                                    blocks,
                                )
                            });
                            match first {
                                Some(b) if b == iron => ore += 1,
                                Some(b) if rock.contains(&b) => stone += 1,
                                _ => other += 1,
                            }
                        }
                    }
                    let coloured = gen.rock_colour(x + dx * 8, foot + 12, z + dz * 8).is_some();
                    if other * 5 > stone || coloured != canyon {
                        continue;
                    }
                    let eye = [
                        (x - dx * back) as f32 + 0.5,
                        (foot + up) as f32,
                        (z - dz * back) as f32 + 0.5,
                    ];
                    let look = [dx as f32, if back < 60 { 0.12 } else { -0.05 }, dz as f32];
                    println!("CLIFF {text}: foot {foot}, top {top}, face {stone} rock {ore} iron {other} else; --eye {},{},{} --look {},{},{}", eye[0], eye[1], eye[2], look[0], look[1], look[2]);
                    return (eye, look);
                }
            }
        }
    }
    panic!("no such wall");
}
