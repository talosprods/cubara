//! **The cover pass's guarantee, held without a GPU** (issue #423;
//! `docs/PHASE3_ARCHITECTURE.md` §9.25).
//!
//! A coarse node drawn late -- nearer than the distance at which it should
//! already have split, its finer nodes not meshed yet -- draws its top faces
//! a second time, raised by its rise (`cubara_render::late::late_rise`)
//! toward the highest column under each (`WorldGen::cell_envelope`), walled
//! (`cover.wgsl`). Two things make that a guarantee rather than a guess, and
//! both are worked out here from the game's own selection, bands and
//! columns over the gate's four flights:
//!
//! - **At rest nothing rises**: no node the selection draws at an eye stands
//!   late at that eye, so the cover pass draws nothing and no golden, gate
//!   flight or resting frame can change.
//! - **Late, it stands over all that replaces it**: for a node selected at an
//!   earlier eye and still drawn at a later one -- a slow machine -- the
//!   raised top over every column is at or above what the finished frame at
//!   the later eye draws there in the node's rows, finer level, morph and
//!   all.

#[cfg(test)]
mod tests {
    use std::collections::{HashMap, HashSet};

    use cubara_voxel::ChunkCoord;
    use cubara_world::morph::{morph_bands, morph_factor, morph_metric};
    use cubara_world::node::{desired_nodes_3d, NodeKey, DEFAULT_RING_SCHEDULE};
    use cubara_world::{World, WorldGen};
    use glam::Vec3;

    use crate::flight::{toward_peak, FLY_SPEED};
    use crate::streaming::{lod_bands, VERTICAL_LOD_SQUASH};
    use cubara_render::late::LateBands;

    /// The gate's four flights: start, look, seconds (`flight`'s
    /// `gate_flight`).
    fn flights(gen: &WorldGen) -> Vec<(&'static str, [f32; 3], [f32; 3], f32)> {
        flights_from(gen, [0.0; 3])
    }

    /// The same flights, their three starts moved by `by` (the game's land
    /// has no ground at the origin worth flying over: the ground's own column,
    /// found by rule, and its height).
    fn flights_from(gen: &WorldGen, by: [f32; 3]) -> Vec<(&'static str, [f32; 3], [f32; 3], f32)> {
        let (peak_start, peak_look) = toward_peak(gen);
        let at = |p: [f32; 3]| [p[0] + by[0], p[1] + by[1], p[2] + by[2]];
        vec![
            ("low", at([8.0, 120.0, 8.0]), [1.0, -0.15, 0.3], 20.0),
            ("high", at([8.0, 400.0, 8.0]), [1.0, -0.35, 0.3], 20.0),
            ("down", at([8.0, 450.0, 8.0]), [0.4, -0.8, 0.2], 15.0),
            ("peak", peak_start, peak_look, 30.0),
        ]
    }

    fn eye_at(start: [f32; 3], look: [f32; 3], t: f32) -> Vec3 {
        Vec3::from(start) + Vec3::from(look).normalize() * FLY_SPEED * t
    }

    fn selection(eye: Vec3) -> Vec<NodeKey> {
        desired_nodes_3d(
            ChunkCoord::from_world_pos(eye.to_array()),
            VERTICAL_LOD_SQUASH,
            DEFAULT_RING_SCHEDULE,
        )
    }

    /// A node's box in blocks, `max` exclusive.
    fn node_box(node: NodeKey) -> (Vec3, Vec3) {
        let o = node.world_origin();
        let side = (16 * node.extent_chunks()) as f32;
        let min = Vec3::new(o[0] as f32, o[1] as f32, o[2] as f32);
        (min, min + Vec3::splat(side))
    }

    /// The game's bands as it hands them to the renderer under the morph
    /// (`crate::streaming::lod_bands`): drawn, and the schedule's beside
    /// them.
    fn morphing() -> LateBands {
        bands(true, cubara_render::Transition::Morph)
    }

    fn bands(morph: bool, transition: cubara_render::Transition) -> LateBands {
        let (drawn, schedule) = lod_bands(
            DEFAULT_RING_SCHEDULE,
            VERTICAL_LOD_SQUASH,
            morph,
            transition,
        );
        LateBands { drawn, schedule }
    }

    fn rise_by(node: NodeKey, eye: Vec3, bands: &LateBands) -> f32 {
        let (min, max) = node_box(node);
        cubara_render::late::late_rise(min, max, node.level, eye, bands)
    }

    fn rise(node: NodeKey, eye: Vec3) -> f32 {
        rise_by(node, eye, &morphing())
    }

    /// **At rest nothing rises.** Every node the selection draws at an eye,
    /// at every quarter second of the gate's four flights, stands at rise 0
    /// there. The finer band ends where the selection splits a node
    /// (`cubara_world::morph::outer_margin`), and the rise is measured at the
    /// node's nearest point as the selection measures a node. Goes red if
    /// the rise is read a chunk nearer (a margin the band does not leave).
    ///
    /// **Whatever the transition**: the same holds by the bands the game
    /// hands over under `--transition dither` and under `--no-morph`, where
    /// the rise is a step at the band's end and a node a hair inside it
    /// would stand wholly late, at rest, on every frame.
    #[test]
    fn no_node_drawn_at_rest_stands_late() {
        let gen = WorldGen::over_test_land(cubara_world::DEFAULT_SEED);
        let (mut nodes, mut eyes) = (0usize, 0usize);
        let every = [
            ("the morph", morphing()),
            ("dither", bands(true, cubara_render::Transition::Dither)),
            ("--no-morph", bands(false, cubara_render::Transition::Morph)),
        ];
        for (name, start, look, seconds) in flights(&gen) {
            let mut t = 0.0;
            while t <= seconds {
                let eye = eye_at(start, look, t);
                for node in selection(eye) {
                    for (how, bands) in &every {
                        let r = rise_by(node, eye, bands);
                        assert_eq!(
                            r, 0.0,
                            "{name} at t {t}, {how}: {node:?} stands {r} late at rest"
                        );
                    }
                    nodes += 1;
                }
                eyes += 1;
                t += 0.25;
            }
        }
        assert!(eyes > 300 && nodes > 300_000, "{eyes} eyes, {nodes} nodes");
    }

    /// **The bands reach the renderer whatever the transition** (the review
    /// of 2026-12-09 on #484): under `--transition dither` and `--no-morph`
    /// the game draws no morph and still hands over the schedule's bands
    /// for lateness, so a node inside its finer level's band stands late --
    /// wholly. Under the morph both are the schedule's, as before. Goes red
    /// with the late bands handed over only where the morph is drawn, which
    /// is how it was first written: no node ever stood late under dither.
    #[test]
    fn the_late_bands_are_the_schedules_whatever_the_transition() {
        use cubara_render::{MorphParams, Transition};
        let schedule = crate::streaming::morph_params();
        assert_ne!(schedule, MorphParams::OFF);
        for (morph, transition, drawn) in [
            (true, Transition::Morph, schedule),
            (false, Transition::Morph, MorphParams::OFF),
            (true, Transition::Dither, MorphParams::OFF),
            (false, Transition::Dither, MorphParams::OFF),
        ] {
            let b = bands(morph, transition);
            assert_eq!(
                b.drawn, drawn,
                "morph {morph}, {transition:?}: what is drawn"
            );
            assert_eq!(
                b.schedule, schedule,
                "morph {morph}, {transition:?}: what lateness goes by"
            );
            // A level-3 node 300 blocks off, well inside level 2's band
            // (416 to 480): late however the swap is shown, and wholly.
            let node = NodeKey::new(3, [3, 0, 0]);
            let eye = Vec3::new(84.0, 40.0, 64.0);
            assert_eq!(rise_by(node, eye, &b), 1.0, "morph {morph}, {transition:?}");
        }
    }

    /// The world's columns and cells, asked once each.
    struct Ground {
        gen: WorldGen,
        tops: HashMap<(i32, i32, i32), i32>,
        envelopes: HashMap<(i32, i32, i32), i32>,
    }

    impl Ground {
        fn cell(x: i32, z: i32, w: i32) -> (i32, i32, i32) {
            (x.div_euclid(w) * w, z.div_euclid(w) * w, w)
        }

        fn top(&mut self, x: i32, z: i32, w: i32) -> i32 {
            let key = Self::cell(x, z, w);
            let gen = self.gen.clone();
            *self
                .tops
                .entry(key)
                .or_insert_with(|| gen.cell_top(key.0, key.1, w))
        }

        fn envelope(&mut self, x: i32, z: i32, w: i32) -> i32 {
            let key = Self::cell(x, z, w);
            let gen = self.gen.clone();
            *self
                .envelopes
                .entry(key)
                .or_insert_with(|| gen.cell_envelope(key.0, key.1, w))
        }
    }

    /// **A late node stands over all that replaces it.** A node selected at
    /// an eye 1, 3 and 6 seconds back along each gate flight, and standing
    /// late at the eye of now (`late_rise` over 0): over every column of 16
    /// of its cells, drawn by a printed seed, the finished frame of now
    /// draws a finer level whose top -- moved toward its parent's by its own
    /// morph factor, as `mesh.wgsl` moves it -- lies in the node's rows; the
    /// node's cover there stands at its cell's top raised by its rise toward
    /// the cell's envelope, and is never lower. The finished frame's level
    /// at a column is the finest whose node holding its top is selected.
    ///
    /// A column whose cell's top lies under the node's rows while what
    /// replaces it reaches into them is counted, not asserted: the node has
    /// no top face there to raise (§9.25, what is left). It is counted by
    /// what draws the cell's top instead: the node below, standing late,
    /// whose own cover holds the finer ground; the same node not standing
    /// late enough (open); or a node of another level.
    ///
    /// Goes red with the cover raised to half its rise, with the envelope
    /// taken by the mean, and with the rise read at the node's far side.
    #[test]
    fn a_late_node_stands_over_all_that_replaces_it() {
        let old = WorldGen::over_test_land(cubara_world::DEFAULT_SEED);
        late_node_stands_over("old land", &old, [0.0; 3]);
    }

    /// **The same, over the land the game makes**: the same flights, from dry
    /// land found by rule (`places::dry_land`), as high over its ground, and
    /// the same bound.
    #[test]
    fn a_late_node_stands_over_all_that_replaces_it_on_the_games_land() {
        let maps = WorldGen::new(cubara_world::DEFAULT_SEED);
        let (x, z) = cubara_world::places::dry_land(&maps);
        let ground = maps.surface_height(x, z) as f32;
        late_node_stands_over("maps", &maps, [x as f32, ground, z as f32]);
    }

    fn late_node_stands_over(land: &str, gen: &WorldGen, by: [f32; 3]) {
        let bands = morph_bands(DEFAULT_RING_SCHEDULE, VERTICAL_LOD_SQUASH);
        let mut ground = Ground {
            gen: gen.clone(),
            tops: HashMap::new(),
            envelopes: HashMap::new(),
        };
        let mut seed = 0x0423_c0e7_u64;
        let mut next = |n: u64| {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 33) % n
        };
        let (mut late_nodes, mut columns, mut worst) = (0usize, 0u64, f32::MAX);
        // Columns from below (the cell's top under the node's floor), by
        // what draws that top: a node standing late whose own cover holds
        // the finer ground, one that does not, or a node of another level.
        let (mut below_held, mut below_other) = (0u64, 0u64);
        // Open: the node below drawn at rest (selected at both eyes), or
        // standing late but not as late as the finer ground needs.
        let (mut below_open_rest, mut below_open_short) = (0u64, 0u64);
        for (name, start, look, seconds) in flights_from(gen, by) {
            let mut t = 6.0;
            while t <= seconds {
                let eye = eye_at(start, look, t);
                let now: HashSet<NodeKey> = selection(eye).into_iter().collect();
                for back in [1.0, 3.0, 6.0] {
                    let then: HashSet<NodeKey> = selection(eye_at(start, look, t - back))
                        .into_iter()
                        .collect();
                    let mut late: Vec<NodeKey> = then
                        .iter()
                        .copied()
                        .filter(|n| n.level >= 1 && !now.contains(n))
                        .collect();
                    late.sort();
                    for node in late {
                        let r = rise(node, eye);
                        if r <= 0.0 {
                            continue;
                        }
                        late_nodes += 1;
                        let (min, max) = node_box(node);
                        let (y0, y1) = (min.y as i32, max.y as i32);
                        let w = node.extent_chunks();
                        for _ in 0..16 {
                            let (cx, cz) = (next(16) as i32, next(16) as i32);
                            let (x0, z0) = (min.x as i32 + cx * w, min.z as i32 + cz * w);
                            let own = ground.top(x0, z0, w);
                            let lift = r * (ground.envelope(x0, z0, w) - own) as f32;
                            for z in z0..z0 + w {
                                for x in x0..x0 + w {
                                    // The finished frame's level here: the
                                    // finest whose node holding its top is
                                    // selected now.
                                    let Some((level, top)) = (0..node.level).find_map(|l| {
                                        let top = ground.top(x, z, 1 << l);
                                        let extent = 16 << l;
                                        let key = NodeKey::new(
                                            l,
                                            [
                                                x.div_euclid(extent),
                                                top.div_euclid(extent),
                                                z.div_euclid(extent),
                                            ],
                                        );
                                        now.contains(&key).then_some((l, top))
                                    }) else {
                                        continue;
                                    };
                                    if !(y0..y1).contains(&top) {
                                        continue;
                                    }
                                    let parent = ground.top(x, z, 2 << level);
                                    let f = bands[level as usize].map_or(0.0, |band| {
                                        let at = [x as f32 + 0.5, (top + 1) as f32, z as f32 + 0.5];
                                        morph_factor(
                                            // The row is the top block's, in the
                                            // node that draws the face (its floor,
                                            // as the shader passes it; `slab_gap`):
                                            // `top + 1` is the next slab up when
                                            // the top is its last row, and nearer
                                            // an eye above. `at` keeps the vertex.
                                            morph_metric(
                                                at,
                                                top as f32,
                                                level,
                                                eye.to_array(),
                                                VERTICAL_LOD_SQUASH,
                                            ),
                                            band,
                                        )
                                    });
                                    // Moved both ways, as `mesh.wgsl` moves
                                    // it: its delta is signed.
                                    let drawn = top as f32 + f * (parent - top) as f32;
                                    columns += 1;
                                    if own >= y1 {
                                        // The cell's ground stands over
                                        // the node: no sky here.
                                        continue;
                                    }
                                    if own < y0 {
                                        // The node below that holds the
                                        // cell's top raises it only if it
                                        // stands late itself.
                                        let holder = NodeKey::new(
                                            node.level,
                                            [
                                                node.pos[0],
                                                own.div_euclid(16 << node.level),
                                                node.pos[2],
                                            ],
                                        );
                                        if !then.contains(&holder) {
                                            below_other += 1;
                                            continue;
                                        }
                                        let r_holder = if now.contains(&holder) {
                                            0.0
                                        } else {
                                            rise(holder, eye)
                                        };
                                        let envelope = ground.envelope(x0, z0, w);
                                        let held = own as f32 + r_holder * (envelope - own) as f32;
                                        if held >= drawn - 1e-3 {
                                            below_held += 1;
                                        } else if r_holder == 0.0 {
                                            below_open_rest += 1;
                                        } else {
                                            below_open_short += 1;
                                        }
                                        continue;
                                    }
                                    let cover = own as f32 + lift;
                                    worst = worst.min(cover - drawn);
                                    assert!(
                                        cover >= drawn - 1e-3,
                                        "{land}, {name} at t {t} ({back} s late): {node:?} rises {r} to \
                                         {cover} over ({x}, {z}), where level {level} draws {drawn}"
                                    );
                                }
                            }
                        }
                    }
                }
                t += 2.0;
            }
        }
        eprintln!(
            "{land}: late nodes {late_nodes}, columns {columns}, least headroom {worst:.2} blocks; \
             from below {}: held by the late node below {below_held}, open {} (the node \
             below at rest {below_open_rest}, late too little {below_open_short}), under a \
             node of another level {below_other}",
            below_held + below_open_rest + below_open_short + below_other,
            below_open_rest + below_open_short
        );
        assert!(
            late_nodes > 500 && columns > 100_000,
            "{land}: {late_nodes} late nodes, {columns} columns"
        );
    }

    /// **What the cover pass draws while late** (§9.25's cost): the nodes
    /// standing late along the low flight -- selected 3 seconds back, not
    /// now, `late_rise` over 0 -- every eighth meshed as the game meshes it:
    /// its triangles, its top faces', those that rise, and of those the ones
    /// that are not the top the sky sees (a cave's floor, a node under the
    /// ground), which no finer level stands over from the sky's side. A
    /// measurement: ignored, printed.
    #[test]
    #[ignore = "a measurement: what the cover pass draws while late"]
    fn print_cover_geometry() {
        let world = World::over_test_land(cubara_world::DEFAULT_SEED);
        let snapshot = world.snapshot();
        let gen = WorldGen::over_test_land(world.seed());
        let registry = cubara_render::load_registry();
        let blocks = cubara_world::TerrainBlocks::from_registry(&registry);
        let (_, start, look, _) = flights(&gen)[0];
        let mut seen = HashSet::new();
        // Per level: nodes, triangles, top triangles, rising top
        // triangles, of which not the sky's top, the mesh's bytes and the
        // cover's own (88 a top that rises).
        let mut count = [[0u64; 7]; 4];
        for t in [6.0f32, 9.0, 12.0, 15.0, 18.0] {
            let eye = eye_at(start, look, t);
            let now: HashSet<NodeKey> = selection(eye).into_iter().collect();
            let mut late: Vec<NodeKey> = selection(eye_at(start, look, t - 3.0))
                .into_iter()
                .filter(|n| n.level >= 1 && !now.contains(n) && rise(*n, eye) > 0.0)
                .collect();
            late.sort();
            for node in late.into_iter().step_by(8) {
                if !seen.insert(node) {
                    continue;
                }
                let Some(g) =
                    cubara_world::mesh::mesh_node(&snapshot, &registry, &|_| 0, node, blocks)
                else {
                    continue;
                };
                let [ox, oy, oz] = node.world_origin();
                let w = node.extent_chunks();
                let c = &mut count[node.level as usize];
                c[0] += 1;
                c[1] += g.mesh.indices.len() as u64 / 3;
                c[5] += (g.mesh.vertices.len() * 16 + g.mesh.indices.len() * 4) as u64;
                c[6] += g.late_cover.bytes();
                // The tops that rise, by their low corner: what the cover
                // holds a copy of (`cubara_voxel::LateCover`).
                let rises: HashSet<(u32, u32, u32)> = g
                    .late_cover
                    .vertices
                    .chunks(4)
                    .map(|q| q[0].position())
                    .collect();
                for quad in g.mesh.quads() {
                    if quad[0].face() != cubara_voxel::Face::PosY {
                        continue;
                    }
                    c[2] += 2;
                    let low = (
                        quad.iter().map(|v| v.x()).min().unwrap(),
                        quad[0].y(),
                        quad.iter().map(|v| v.z()).min().unwrap(),
                    );
                    if !rises.contains(&low) {
                        continue;
                    }
                    c[3] += 2;
                    let span = |f: fn(&cubara_voxel::Vertex) -> u32| {
                        let lo = quad.iter().map(f).min().unwrap() as i32;
                        let hi = quad.iter().map(f).max().unwrap() as i32;
                        lo / w..(hi + w - 1) / w
                    };
                    let row = quad[0].y() as i32;
                    let sky = span(|v| v.z()).any(|cz| {
                        span(|v| v.x())
                            .any(|cx| gen.cell_top(ox + cx * w, oz + cz * w, w) + 1 - oy == row)
                    });
                    c[4] += (!sky) as u64 * 2;
                }
            }
        }
        for (level, c) in count.iter().enumerate().skip(1) {
            let pct = |a: u64, b: u64| 100.0 * a as f64 / b.max(1) as f64;
            println!(
                "level {level}: {} late nodes meshed, {} triangles; tops {} ({:.0}%), rising {} \
                 ({:.0}% of tops), of which not the sky's top {} ({:.0}%); the cover's three \
                 instances of the tops that rise: {:.2}x the node's own triangles; its own \
                 copy of their corners: {} bytes beside the mesh's {} (+{:.1}%)",
                c[0],
                c[1],
                c[2],
                pct(c[2], c[1]),
                c[3],
                pct(c[3], c[2]),
                c[4],
                pct(c[4], c[3]),
                3.0 * c[3] as f64 / c[1].max(1) as f64,
                c[6],
                c[5],
                pct(c[6], c[5]),
            );
        }
    }
}
